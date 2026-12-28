mod package;
mod portable;

use package::{Release, LIMIT};
use portable::Install;
use reqwest::{redirect, Client, Response};
use semver::Version;
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::watch;

const BASE: &str = "https://github.com/JoeMarsh/PoEEngine-Overlay/releases";
const NETWORK: &str = "Couldn’t download the update. Try again later.";
const INVALID: &str = "Update verification failed. Current version kept.";
const STORAGE: &str = "Can’t save update. Check free space and folder permissions.";
const RETRY: &str = "Update didn’t start. Check manually to retry.";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Idle,
    Checking,
    Downloading,
    Restarting,
    Retry,
}

#[derive(Clone, Serialize)]
pub(crate) struct Status {
    version: &'static str,
    #[serde(rename = "readyVersion")]
    ready_version: Option<String>,
    available: bool,
    automatic: bool,
    phase: Phase,
    message: String,
}

impl Status {
    fn busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Checking | Phase::Downloading | Phase::Restarting
        )
    }

    fn commit_verified(&mut self, install: &Install, stage: &Path, version: String, manual: bool) {
        // A later check can change the message while this package is still ready.
        if install.commit(stage, manual).is_ok() {
            self.phase = Phase::Idle;
            self.message = format!("v{version} verified. Ready on next launch.");
            self.ready_version = Some(version);
        } else {
            self.message = STORAGE.into();
            self.phase = Phase::Retry;
        }
    }

    fn set_automatic(&mut self, install: &Install, enabled: bool) -> Result<()> {
        if self.phase == Phase::Restarting {
            return Err("The Overlay is restarting.");
        }
        install.set_automatic(enabled).map_err(|_| STORAGE)?;
        self.automatic = enabled;
        if !enabled && !install.next.join("manual").is_file() {
            self.ready_version = None;
        }
        if !self.busy() && self.ready_version.is_none() {
            self.message = if enabled {
                "Automatic updates on."
            } else {
                "Automatic updates off."
            }
            .into();
        }
        Ok(())
    }
}

struct Control {
    status: Status,
    started: bool,
    cancel: Option<watch::Sender<()>>,
}

pub(crate) struct Updater {
    install: Option<Arc<Install>>,
    control: Mutex<Control>,
}

impl Updater {
    pub fn bootstrap() -> Option<Self> {
        if portable::handle_relaunch() {
            return None;
        }
        let mut phase = Phase::Idle;
        let (install, message) = match package::public_key() {
            None => (None, "This build has no update key."),
            Some(key) => match Install::start(key) {
                Ok(None) => return None,
                Ok(Some(i)) => {
                    let msg = if i.rollback || i.next.join("trying").is_file() {
                        phase = Phase::Retry;
                        RETRY
                    } else if i.automatic() {
                        "Checks automatically on GitHub."
                    } else {
                        "Automatic updates off."
                    };
                    (Some(Arc::new(i)), msg)
                }
                Err(e) if e.raw_os_error() == Some(32) => return None, // another launcher owns the lock
                Err(_)
                    if std::env::args_os()
                        .nth(1)
                        .is_some_and(|s| s == portable::CHILD) =>
                {
                    return None
                }
                Err(_) => (None, "Updates need a writable portable folder."),
            },
        };
        let status = Status {
            available: install.is_some(),
            version: env!("CARGO_PKG_VERSION"),
            ready_version: None,
            automatic: install.as_ref().is_some_and(|i| i.automatic()),
            phase,
            message: message.into(),
        };
        Some(Self {
            install,
            control: Mutex::new(Control {
                status,
                started: false,
                cancel: None,
            }),
        })
    }
}

// A managed build becomes the known-good version only once the main UI
// has loaded, rendered its first snapshot and bound its controls.
#[tauri::command]
pub(crate) fn update_status(app: AppHandle, state: State<'_, Updater>) -> Status {
    let mut control = state.control.lock().unwrap();
    if let Some(install) = &state.install {
        if !control.started {
            control.started = true;
            if install.confirm().is_err() {
                control.status.available = false;
                control.status.message = STORAGE.into();
            } else {
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    loop {
                        start_check(&app, false);
                        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
                    }
                });
            }
        }
    }
    control.status.clone()
}

#[tauri::command]
pub(crate) fn automatic_updates(enabled: bool, state: State<'_, Updater>) -> Result<Status> {
    let mut control = state.control.lock().unwrap();
    let install = state.install.as_ref().ok_or(STORAGE)?;
    control.status.set_automatic(install, enabled)?;
    if !enabled {
        if let Some(cancel) = &control.cancel {
            let _ = cancel.send(());
        }
    }
    Ok(control.status.clone())
}

#[tauri::command]
pub(crate) fn check_for_update(app: AppHandle) {
    start_check(&app, true);
}

#[tauri::command]
pub(crate) async fn restart_for_update(app: AppHandle, version: String) -> Result<Status> {
    let state = app.state::<Updater>();
    let install = state.install.clone().ok_or(STORAGE)?;
    {
        let mut control = state.control.lock().unwrap();
        if !control.started
            || !control.status.available
            || control.status.busy()
            || control.status.ready_version.as_deref() != Some(version.as_str())
        {
            return Ok(control.status.clone());
        }
        control.status.phase = Phase::Restarting;
        control.status.message = "Verifying the update before restart…".into();
        let _ = app.emit("update-status", &control.status);
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        install
            .verify_pending(&version)
            .map_err(|_| (INVALID, true))?;
        install.queue_relaunch().map_err(|_| {
            (
                "Couldn’t restart. Quit and reopen the original Overlay executable.",
                false,
            )
        })
    })
    .await
    .unwrap_or(Err((INVALID, true)));
    if let Err((message, discard)) = result {
        let mut control = state.control.lock().unwrap();
        if discard {
            control.status.ready_version = None;
        }
        control.status.phase = Phase::Retry;
        control.status.message = message.into();
        let _ = app.emit("update-status", &control.status);
        return Ok(control.status.clone());
    }
    let status = state.control.lock().unwrap().status.clone();
    app.exit(0);
    Ok(status)
}

fn start_check(app: &AppHandle, manual: bool) {
    let state = app.state::<Updater>();
    let Some(install) = state.install.clone() else {
        return;
    };
    let mut control = state.control.lock().unwrap();
    if !control.started
        || !control.status.available
        || control.status.busy()
        || (!manual && !control.status.automatic)
    {
        return;
    }
    let (tx, mut cancel) = watch::channel(());
    control.cancel = (!manual).then_some(tx);
    control.status.phase = Phase::Checking;
    control.status.message = "Checking GitHub…".into();
    let _ = app.emit("update-status", &control.status);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        // Only cancel the network phase. A blocking extraction must finish
        // before another check may reuse its staging directory.
        let result = tokio::select! {
            _ = cancel.changed(), if !manual => Err("Automatic updates off."),
            result = download(&install, manual, &handle) => result,
        };
        let result = match result {
            Ok(Some(download)) => tauri::async_runtime::spawn_blocking(move || download.unpack())
                .await
                .unwrap_or(Err(INVALID))
                .map(Some),
            Ok(None) => Ok(None),
            Err(msg) => Err(msg),
        };
        let state = handle.state::<Updater>();
        let mut control = state.control.lock().unwrap();
        control.status.phase = Phase::Idle;
        if !manual && cancel.has_changed().unwrap_or(true) {
            control.status.message = "Automatic check cancelled.".into();
        } else {
            match result {
                Ok(Some((stage, version))) => {
                    control
                        .status
                        .commit_verified(&install, &stage, version, manual);
                }
                Ok(None) => control.status.message = "Up to date.".into(),
                Err(msg) => {
                    control.status.phase = Phase::Retry;
                    control.status.message = msg.into();
                }
            }
        }
        control.cancel = None;
        let _ = handle.emit("update-status", &control.status);
        drop(control);
        // The next check also sweeps this folder after interrupted cleanup.
        let retired = install.root.join("retired");
        if package::regular(&retired, true).is_ok() {
            let _ = fs::remove_dir_all(retired);
        }
    });
}

async fn get(client: &Client, url: String, limit: u64) -> Result<Response> {
    let response = client.get(url).send().await.map_err(|_| NETWORK)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(NETWORK);
    }
    if response.content_length().is_some_and(|len| len > limit) {
        return Err(INVALID);
    }
    Ok(response)
}

struct Download {
    release: Release,
    envelope: Vec<u8>,
    stage: PathBuf,
    file: fs::File,
}

impl Download {
    fn unpack(self) -> Result<(PathBuf, String)> {
        self.release
            .extract(self.file, &self.stage.join("app"))
            .map_err(|_| INVALID)?;
        fs::remove_file(self.stage.join("package.zip")).map_err(|_| STORAGE)?;
        fs::write(self.stage.join("release.json"), self.envelope).map_err(|_| STORAGE)?;
        Ok((self.stage, self.release.version))
    }
}

async fn download(install: &Install, manual: bool, app: &AppHandle) -> Result<Option<Download>> {
    let client = Client::builder()
        .https_only(true)
        .user_agent("PoEEngine-Overlay-Updater")
        .redirect(redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && matches!(
                    url.host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| NETWORK)?;
    let mut response = get(
        &client,
        format!("{BASE}/latest/download/overlay-update.json"),
        LIMIT,
    )
    .await?;
    let mut envelope = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if envelope.len() + chunk.len() > LIMIT as usize {
            return Err(INVALID);
        }
        envelope.extend_from_slice(&chunk);
    }
    let release = Release::verify(&envelope, &install.key).map_err(|_| INVALID)?;
    let version = release.number().map_err(|_| INVALID)?;
    if !should_stage(install, &version, manual)? {
        return Ok(None);
    }
    {
        let state = app.state::<Updater>();
        let mut control = state.control.lock().unwrap();
        control.status.phase = Phase::Downloading;
        control.status.message = format!("Downloading v{version}…");
        let _ = app.emit("update-status", &control.status);
    }
    let url = format!("{BASE}/download/v{version}/poe2_overlay-v{version}-windows-x86_64.zip");
    let mut response = get(&client, url, release.size).await?;
    let stage = install.staging().map_err(|_| STORAGE)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(stage.join("package.zip"))
        .map_err(|_| STORAGE)?;
    let mut remaining = release.size;
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        remaining = remaining.checked_sub(chunk.len() as u64).ok_or(INVALID)?;
        file.write_all(&chunk).map_err(|_| STORAGE)?;
    }
    if remaining != 0 {
        return Err(INVALID);
    }
    Ok(Some(Download {
        release,
        envelope,
        stage,
        file,
    }))
}

fn should_stage(install: &Install, version: &Version, manual: bool) -> Result<bool> {
    if *version <= Version::parse(env!("CARGO_PKG_VERSION")).unwrap() {
        return Ok(false);
    }
    if let Ok(existing) = Release::installed(&install.next, &install.key) {
        let other = existing.number().map_err(|_| INVALID)?;
        if *version < other {
            return Err(INVALID);
        }
        if *version == other && !manual {
            if install.next.join("trying").is_file() {
                return Err(RETRY);
            }
            if install.next.join("auto").is_file() || install.next.join("manual").is_file() {
                return Err("Update verified. Ready on next launch.");
            }
        }
    }
    Ok(true)
}
