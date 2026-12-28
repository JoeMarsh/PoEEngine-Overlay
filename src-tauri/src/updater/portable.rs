//! The original portable executable stays in place. Its only job before Tauri
//! starts is to select and supervise a verified, newer application, if any.
use super::package::{regular, Key, Release, EXE};
use semver::Version;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const DIR: &str = ".poe2-updates";
const SLOTS: [&str; 2] = ["a", "b"];
pub(super) const CHILD: &str = "--poe2-managed";
const RELAUNCH: &str = "--poe2-relaunch";
const OWNER: &str = "overlay-v1";
pub(super) const OFF: &str = "automatic.off";

pub(super) struct Install {
    pub root: PathBuf,
    pub next: PathBuf,
    pub running: Option<PathBuf>,
    pub key: Key,
    pub rollback: bool,
    _lock: File,
}

fn lock(root: &Path, name: &str) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .truncate(false)
        .create(true)
        .share_mode(0)
        .open(root.join(name))
}

// Never accept a launch path from the UI or from command-line arguments.
fn launcher(exe: &Path, managed: bool) -> io::Result<PathBuf> {
    let invalid = io::ErrorKind::InvalidInput;
    let dir = exe.parent().ok_or(invalid)?;
    let original = if managed {
        let slot = dir.parent().ok_or(invalid)?;
        let root = slot.parent().ok_or(invalid)?;
        if !dir.ends_with("app") || !SLOTS.iter().any(|s| slot.ends_with(s)) || !root.ends_with(DIR)
        {
            return Err(invalid.into());
        }
        regular(dir, true)?;
        regular(slot, true)?;
        regular(&slot.join("ready"), false)?;
        root.parent().ok_or(invalid)?.join(EXE)
    } else {
        exe.to_owned()
    };
    let root = original.parent().ok_or(invalid)?.join(DIR);
    regular(&root, true)?;
    regular(&root.join(OWNER), false)?;
    regular(&original, false)?;
    Ok(original)
}

// Older launchers exit immediately if either lock is busy. A short-lived
// copy of the running build waits for both the UI and its supervisor to exit.
fn relaunch(managed: bool) -> io::Result<()> {
    let original = launcher(&std::env::current_exe()?, managed)?;
    let dir = original.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let root = dir.join(DIR);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match lock(&root, "launcher.lock").and_then(|_guard| lock(&root, "running.lock")) {
            Ok(_) => break,
            Err(e) if e.raw_os_error() == Some(32) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e),
        }
    }
    Command::new(&original).current_dir(dir).spawn()?;
    Ok(())
}

pub(super) fn handle_relaunch() -> bool {
    let mut args = std::env::args_os().skip(1);
    if !args.next().is_some_and(|s| s == RELAUNCH) {
        return false;
    }
    if let Err(e) = relaunch(args.next().is_some_and(|s| s == CHILD)) {
        eprintln!("Could not restart the portable Overlay: {e}");
    }
    true
}

fn candidates(
    root: &Path,
    key: &Key,
    current: &Version,
) -> Vec<(Version, PathBuf, &'static str, Release)> {
    let mut list = Vec::new();
    for name in SLOTS {
        let slot = root.join(name);
        let Ok(release) = Release::installed(&slot, key) else {
            continue;
        };
        let Ok(version) = release.number() else {
            continue;
        };
        if version <= *current {
            continue;
        }
        for marker in ["ready", "manual", "auto"] {
            if marker == "auto" && root.join(OFF).try_exists().unwrap_or(true) {
                continue;
            }
            if slot.join(marker).is_file() {
                list.push((version, slot, marker, release));
                break;
            }
        }
    }
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list
}

fn handoff(
    root: &Path,
    key: &Key,
    current: &Version,
    mut run: impl FnMut(&Path, bool) -> io::Result<()>,
) -> (bool, bool) {
    let mut rollback = false;
    for (_, slot, marker, release) in candidates(root, key, current) {
        let app = slot.join("app");
        // Consume a trial before spawning. Power loss or a pre-render crash
        // leaves 'trying', which cannot be selected again automatically.
        let trial = marker != "ready";
        if trial && fs::rename(slot.join(marker), slot.join("trying")).is_err() {
            continue;
        }
        if release.check_tree(&app).is_err()
            || run(&app, rollback).is_err()
            || !slot.join("ready").is_file()
        {
            rollback = true;
            continue;
        }
        return (true, rollback);
    }
    (false, rollback)
}

impl Install {
    pub fn verify_pending(&self, expected: &str) -> io::Result<()> {
        let release = Release::installed(&self.next, &self.key)?;
        let manual = self.next.join("manual");
        let marker = if manual.is_file() {
            manual
        } else if self.automatic() {
            self.next.join("auto")
        } else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        regular(&marker, false)?;
        if release.version != expected
            || release.number()? <= Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
            || self.next.join("trying").try_exists()?
            || self.next.join("ready").try_exists()?
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        release.check_tree(&self.next.join("app"))
    }

    pub fn queue_relaunch(&self) -> io::Result<()> {
        let exe = std::env::current_exe()?;
        launcher(&exe, self.running.is_some())?;
        let mut helper = Command::new(&exe);
        helper.arg(RELAUNCH);
        if self.running.is_some() {
            helper.arg(CHILD);
        }
        helper.spawn()?;
        Ok(())
    }

    // None means the managed process has handled this launch.
    pub fn start(key: Key) -> io::Result<Option<Self>> {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if std::env::args_os().nth(1).is_some_and(|s| s == CHILD) {
            let slot = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
            let root = slot.parent().ok_or(io::ErrorKind::InvalidInput)?;
            if !root.ends_with(DIR)
                || !dir.ends_with("app")
                || !SLOTS.iter().any(|s| slot.ends_with(s))
                || Release::installed(slot, &key)?.version != env!("CARGO_PKG_VERSION")
            {
                return Ok(None);
            }
            return Ok(Some(Self {
                root: root.into(),
                next: root.join(if slot.ends_with("a") { "b" } else { "a" }),
                running: Some(slot.into()),
                key,
                rollback: std::env::args_os().nth(2).is_some_and(|s| s == "rollback"),
                _lock: lock(root, "running.lock")?,
            }));
        }

        let root = dir.join(DIR);
        match fs::create_dir(&root) {
            Ok(()) => {
                File::create_new(root.join(OWNER))?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                regular(&root, true)?;
                regular(&root.join(OWNER), false)?;
            }
            Err(e) => return Err(e),
        }
        let guard = lock(&root, "launcher.lock")?;
        // A managed child may have outlived an interrupted launcher.
        drop(lock(&root, "running.lock")?);
        let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let (launched, rollback) = handoff(&root, &key, &current, |app, recovery| {
            let mut cmd = Command::new(app.join(EXE));
            cmd.current_dir(app).arg(CHILD);
            if recovery {
                cmd.arg("rollback");
            }
            cmd.status().map(|_| ())
        });
        if launched {
            return Ok(None);
        }
        Ok(Some(Self {
            next: root.join("a"),
            root,
            key,
            running: None,
            rollback,
            _lock: guard,
        }))
    }

    pub fn confirm(&self) -> io::Result<()> {
        if let Some(slot) = &self.running {
            if !slot.join("ready").is_file() {
                fs::rename(slot.join("trying"), slot.join("ready"))?;
            }
        }
        Ok(())
    }

    pub fn automatic(&self) -> bool {
        !self.root.join(OFF).try_exists().unwrap_or(true)
    }

    pub fn set_automatic(&self, enabled: bool) -> io::Result<()> {
        let off = self.root.join(OFF);
        if enabled {
            if off.try_exists()? {
                fs::remove_file(off)?;
            }
        } else {
            if !off.try_exists()? {
                File::create_new(off)?;
            }
            if regular(&self.next, true).is_ok() && self.next.join("auto").try_exists()? {
                fs::remove_file(self.next.join("auto"))?;
            }
        }
        Ok(())
    }

    pub fn staging(&self) -> io::Result<PathBuf> {
        for dir in ["partial", "retired"] {
            let path = self.root.join(dir);
            if path.try_exists()? {
                regular(&path, true)?;
                fs::remove_dir_all(&path)?;
            }
        }
        let path = self.root.join("partial");
        fs::create_dir(&path)?;
        Ok(path)
    }

    pub fn commit(&self, stage: &Path, manual: bool) -> io::Result<()> {
        File::create_new(stage.join(if manual { "manual" } else { "auto" }))?;
        // Never retire the previous slot while a trial is unconfirmed.
        if self
            .running
            .as_ref()
            .is_some_and(|s| !s.join("ready").is_file())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // Keep slow recursive cleanup out of the UI control lock.
        let retired = self.root.join("retired");
        if self.next.try_exists()? {
            regular(&self.next, true)?;
            fs::rename(&self.next, &retired)?;
        }
        if let Err(e) = fs::rename(stage, &self.next) {
            let _ = fs::rename(retired, &self.next);
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
