//! Only signed metadata can select an archive. Only its inventory may be extracted.
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{digest, signature};
use semver::Version;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::windows::fs::MetadataExt,
    path::Path,
};

pub(super) const EXE: &str = "poe2_overlay.exe";
pub(super) const LIMIT: u64 = 4 << 20;
const EXPANDED: u64 = 1 << 30;
const TARGET: &str = "JoeMarsh/PoEEngine-Overlay/windows-x86_64/v1";
pub(super) type Key = [u8; 32];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Release {
    target: String,
    pub version: String,
    pub size: u64,
    sha256: String,
    files: BTreeMap<String, String>,
}

fn require(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

pub(super) fn public_key() -> Option<Key> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    STANDARD
        .decode(include_str!("../../updater.pub").trim())
        .ok()?
        .try_into()
        .ok()
}

// Reject Windows aliases, device names, ADS, separators and traversal before joining.
fn valid_name(name: &str) -> bool {
    if !matches!(
        name,
        EXE | "README.md" | "LICENSE" | "NOTICE" | "PRIVACY.md"
    ) && !name.starts_with("resources/")
    {
        return false;
    }
    name.len() <= 512
        && name.split('/').count() <= 32
        && name.split('/').all(|part| {
            let stem = part
                .split('.')
                .next()
                .unwrap()
                .trim_end()
                .to_ascii_uppercase();
            let device = stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|s| s.chars().count() == 1 && s.chars().all(char::is_numeric));
            !device
                && !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':', '*', '?', '"', '<', '>', '|', '~'])
                && !part.chars().any(char::is_control)
                && !matches!(
                    stem.as_str(),
                    "AUX" | "CON" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
                )
        })
}

pub(super) fn regular(path: &Path, dir: bool) -> io::Result<()> {
    let m = path.symlink_metadata()?;
    require(m.file_attributes() & 0x400 == 0 && if dir { m.is_dir() } else { m.is_file() })
}

fn hash(reader: &mut File) -> io::Result<String> {
    let mut ctx = digest::Context::new(&digest::SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(STANDARD.encode(ctx.finish()))
}

impl Release {
    pub fn verify(bytes: &[u8], key: &Key) -> io::Result<Self> {
        require(bytes.len() as u64 <= LIMIT)?;
        let env: Envelope = serde_json::from_slice(bytes)?;
        let sig = STANDARD.decode(env.signature).unwrap_or_default();
        require(
            signature::UnparsedPublicKey::new(&signature::ED25519, key)
                .verify(env.payload.as_bytes(), &sig)
                .is_ok(),
        )?;
        let release: Self = serde_json::from_str(&env.payload)?;
        let version = release.number()?;
        require(
            release.target == TARGET
                && version.pre.is_empty()
                && version.build.is_empty()
                && (1..=512 << 20).contains(&release.size)
                && release.files.contains_key(EXE)
                && release.files.len() <= 20000,
        )?;
        let mut names = HashSet::new();
        for name in release.files.keys() {
            require(valid_name(name) && names.insert(name.to_lowercase()))?;
        }
        Ok(release)
    }

    pub fn number(&self) -> io::Result<Version> {
        Version::parse(&self.version).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    pub fn installed(slot: &Path, key: &Key) -> io::Result<Self> {
        regular(slot, true)?;
        let path = slot.join("release.json");
        regular(&path, false)?;
        let mut bytes = Vec::new();
        File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
        Self::verify(&bytes, key)
    }

    pub fn extract(&self, mut file: File, app: &Path) -> io::Result<()> {
        file.rewind()?;
        require(file.metadata()?.len() == self.size && hash(&mut file)? == self.sha256)?;
        file.rewind()?;
        let mut archive = zip::ZipArchive::new(file)?;
        require(archive.len() == self.files.len() && !archive.has_overlapping_files()?)?;
        fs::create_dir(app)?;
        let mut left = EXPANDED;
        for i in 0..archive.len() {
            let item = archive.by_index(i)?;
            let name =
                std::str::from_utf8(item.name_raw()).map_err(|_| io::ErrorKind::InvalidData)?;
            require(item.is_file() && self.files.contains_key(name))?;
            let path = app.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut out = File::create_new(path)?;
            let size = item.size();
            require(size <= left && io::copy(&mut item.take(size + 1), &mut out)? == size)?;
            out.flush()?;
            left -= size;
        }
        self.check_tree(app)
    }

    // Re-check all files (including scripts and unexpected DLLs) at every handoff.
    pub fn check_tree(&self, app: &Path) -> io::Result<()> {
        regular(app, true)?;
        let mut dirs = vec![(app.to_owned(), String::new())];
        let mut found = 0;
        let mut left = EXPANDED;
        while let Some((dir, prefix)) = dirs.pop() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                let name = prefix.clone()
                    + &entry
                        .file_name()
                        .into_string()
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                if entry.file_type()?.is_dir() {
                    regular(&path, true)?;
                    let sub = name + "/";
                    require(
                        self.files
                            .range(sub.clone()..)
                            .next()
                            .is_some_and(|(k, _)| k.starts_with(&sub)),
                    )?;
                    dirs.push((path, sub));
                } else {
                    regular(&path, false)?;
                    let expected = self.files.get(&name).ok_or(io::ErrorKind::InvalidData)?;
                    let mut file = File::open(path)?;
                    let size = file.metadata()?.len();
                    require(size <= left && hash(&mut file)? == *expected)?;
                    left -= size;
                    found += 1;
                }
            }
        }
        require(found == self.files.len())
    }
}
