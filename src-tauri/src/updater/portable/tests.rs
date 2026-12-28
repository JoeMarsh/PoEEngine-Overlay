use super::super::Download;
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{
    digest,
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{json, Value};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

const DATA: &str = "resources/PoB2/data/test.txt";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let id = ring::rand::generate::<[u8; 12]>(&SystemRandom::new())
            .unwrap()
            .expose();
        let path = std::env::temp_dir().join(format!("overlay-update-{id:x?}"));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn keypair() -> Ed25519KeyPair {
    let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap()
}

fn signed(pair: &Ed25519KeyPair, payload: &Value) -> Vec<u8> {
    let payload = payload.to_string();
    let signature = STANDARD.encode(pair.sign(payload.as_bytes()));
    json!({ "payload": payload, "signature": signature })
        .to_string()
        .into_bytes()
}

fn fixture(version: &str) -> (Value, Vec<u8>) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut files = json!({});
    let hash = |bytes: &[u8]| STANDARD.encode(digest::digest(&digest::SHA256, bytes));
    for (name, data) in [(EXE, "fake exe"), (DATA, "resource")] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
        files[name] = json!(hash(data.as_bytes()));
    }
    let bytes = zip.finish().unwrap().into_inner();
    (
        json!({"target":"JoeMarsh/PoEEngine-Overlay/windows-x86_64/v1",
        "version": version, "size":bytes.len(), "sha256":hash(&bytes), "files":files}),
        bytes,
    )
}

fn install(root: &Path, pair: &Ed25519KeyPair) -> Install {
    Install {
        root: root.into(),
        next: root.join("a"),
        running: None,
        rollback: false,
        key: pair.public_key().as_ref().try_into().unwrap(),
        _lock: lock(root, "launcher.lock").unwrap(),
    }
}

fn unpack(i: &Install, pair: &Ed25519KeyPair, version: &str) -> (PathBuf, String) {
    let (meta, zip) = fixture(version);
    let envelope = signed(pair, &meta);
    let stage = i.staging().unwrap();
    let path = stage.join("package.zip");
    fs::write(&path, zip).unwrap();
    let download = Download {
        release: Release::verify(&envelope, &i.key).unwrap(),
        file: File::open(path).unwrap(),
        stage,
        envelope,
    };
    download.unpack().unwrap()
}

fn stage(i: &Install, pair: &Ed25519KeyPair, version: &str, manual: bool) {
    let (path, _) = unpack(i, pair, version);
    i.commit(&path, manual).unwrap();
}

#[test]
fn badge_requires_a_committed_update_and_respects_manual_activation() {
    let dir = Temp::new();
    let pair = keypair();
    let i = install(&dir.0, &pair);
    let mut status = super::super::Status {
        version: "1.0.0",
        ready_version: None,
        available: true,
        automatic: true,
        phase: super::super::Phase::Idle,
        message: String::new(),
    };
    let (path, version) = unpack(&i, &pair, "1.1.0");
    status.commit_verified(&i, &path.join("missing"), version.clone(), false);
    assert!(status.ready_version.is_none());
    status.commit_verified(&i, &path, version, false);
    assert_eq!(json!(status)["readyVersion"], "1.1.0");
    status.set_automatic(&i, false).unwrap();
    assert!(status.ready_version.is_none());
    status.set_automatic(&i, true).unwrap();
    assert!(status.ready_version.is_none());
    let (path, version) = unpack(&i, &pair, "1.2.0");
    status.commit_verified(&i, &path, version, true);
    status.set_automatic(&i, false).unwrap();
    assert_eq!(json!(status)["readyVersion"], "1.2.0");
}

#[test]
fn restart_requires_an_eligible_verified_trial_of_the_requested_version() {
    let dir = Temp::new();
    let pair = keypair();
    let i = install(&dir.0, &pair);
    let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let newer = Version::new(current.major + 1, 0, 0).to_string();
    assert!(i.verify_pending(&newer).is_err());
    stage(&i, &pair, &current.to_string(), true);
    assert!(i.verify_pending(&current.to_string()).is_err());
    stage(&i, &pair, &newer, false);
    assert!(i.verify_pending(&newer).is_ok());
    assert!(i.verify_pending("99.99.99").is_err());
    i.set_automatic(false).unwrap();
    assert!(i.verify_pending(&newer).is_err());
    stage(&i, &pair, &newer, true);
    assert!(i.verify_pending(&newer).is_ok());
    fs::write(i.next.join("app").join(DATA), "tampered").unwrap();
    assert!(i.verify_pending(&newer).is_err());
    assert!(i.next.join("manual").exists());
    assert!(!i.next.join("trying").exists());
    stage(&i, &pair, &newer, true);
    assert_eq!(
        handoff(&dir.0, &i.key, &current, |_, _| Ok(())),
        (false, true)
    );
    assert!(i.verify_pending(&newer).is_err());
}

#[test]
fn restart_uses_the_portable_launcher_even_from_a_managed_slot() {
    let dir = Temp::new();
    let root = dir.0.join(DIR);
    let app = root.join("b/app");
    fs::create_dir_all(&app).unwrap();
    let original = dir.0.join(EXE);
    let managed = app.join(EXE);
    File::create_new(&original).unwrap();
    File::create_new(root.join(OWNER)).unwrap();
    assert_eq!(launcher(&original, false).unwrap(), original);
    assert!(launcher(&managed, true).is_err());
    File::create_new(root.join("b/ready")).unwrap();
    assert_eq!(launcher(&managed, true).unwrap(), original);
    assert!(launcher(&dir.0.join("partial/app").join(EXE), true).is_err());
    fs::remove_file(original).unwrap();
    assert!(launcher(&managed, true).is_err());
}

#[test]
fn rejects_foreign_keys_changed_metadata_unsafe_names_and_nonstable_versions() {
    let pair = keypair();
    let key = pair.public_key().as_ref().try_into().unwrap();
    let (meta, _) = fixture("1.2.3");
    assert!(Release::verify(&signed(&keypair(), &meta), &key).is_err());
    let changed = String::from_utf8(signed(&pair, &meta))
        .unwrap()
        .replace("1.2.3", "1.2.4");
    assert!(Release::verify(changed.as_bytes(), &key).is_err());
    for name in [
        "../state.json",
        "resources/../bad",
        "resources/C:/bad",
        "resources/a:b",
        "resources/NUL.txt",
        "resources/a\\..\\x",
        "resources/file.",
        "resources/POB2/DATA/TEST.TXT",
    ] {
        let mut bad = meta.clone();
        bad["files"][name] = json!("anything");
        assert!(
            Release::verify(&signed(&pair, &bad), &key).is_err(),
            "{name}"
        );
    }
    for (field, value) in [
        ("version", json!("1.2.3-rc.1")),
        ("version", json!("1.2.3+meta")),
        ("size", json!(600 << 20)),
        ("target", json!("other")),
    ] {
        let mut bad = meta.clone();
        bad[field] = value;
        assert!(Release::verify(&signed(&pair, &bad), &key).is_err());
    }
}

#[test]
fn tampering_truncation_and_interruption_never_replace_the_running_copy() {
    let dir = Temp::new();
    let pair = keypair();
    let i = install(&dir.0, &pair);
    assert!(lock(&i.root, "launcher.lock").is_err());
    let (meta, bytes) = fixture("1.1.0");
    let release = Release::verify(&signed(&pair, &meta), &i.key).unwrap();
    for mut damaged in [bytes[1..].to_vec(), bytes.clone()] {
        damaged[0] ^= 1;
        let partial = i.staging().unwrap();
        let file = partial.join("package.zip");
        fs::write(&file, damaged).unwrap();
        assert!(release
            .extract(File::open(file).unwrap(), &partial.join("app"))
            .is_err());
        assert!(!partial.join("app").exists());
        assert!(candidates(&dir.0, &i.key, &Version::new(1, 0, 0)).is_empty());
    }
    stage(&i, &pair, "1.1.0", false);
    let app = i.next.join("app");
    let dll = app.join("extra.dll");
    fs::write(&dll, b"extra").unwrap();
    assert!(release.check_tree(&app).is_err());
    fs::remove_file(dll).unwrap();
    fs::write(app.join(DATA), b"changed").unwrap();
    assert_eq!(
        handoff(&dir.0, &i.key, &Version::new(1, 0, 0), |_, _| panic!(
            "tampered"
        )),
        (false, true)
    );
    stage(&i, &pair, "1.1.0", true);
    assert!(release.check_tree(&app).is_ok());
}

#[test]
fn network_replay_never_downgrades_and_failed_trials_need_manual_retry() {
    use super::super::{should_stage, RETRY};
    let dir = Temp::new();
    let pair = keypair();
    let i = install(&dir.0, &pair);
    let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let newer = Version::new(current.major + 1, 0, 0);
    let latest = Version::new(current.major + 2, 0, 0);
    assert_eq!(should_stage(&i, &current, true), Ok(false));
    stage(&i, &pair, &latest.to_string(), false);
    assert!(should_stage(&i, &newer, true).is_err());
    assert_eq!(
        handoff(&dir.0, &i.key, &current, |_, _| Err(
            io::ErrorKind::PermissionDenied.into()
        )),
        (false, true)
    );
    assert_eq!(should_stage(&i, &latest, false), Err(RETRY));
    assert_eq!(should_stage(&i, &latest, true), Ok(true));
}

#[test]
fn opt_out_manual_retry_and_rollback_after_failed_first_launch() {
    let dir = Temp::new();
    let pair = keypair();
    let mut i = install(&dir.0, &pair);
    let current = Version::new(1, 0, 0);
    fs::write(dir.0.join("state.json"), "unchanged").unwrap();
    stage(&i, &pair, "1.1.0", false);
    i.set_automatic(false).unwrap();
    assert!(!i.automatic());
    assert!(candidates(&dir.0, &i.key, &current).is_empty());
    stage(&i, &pair, "1.1.0", true);
    assert!(candidates(&dir.0, &i.key, &Version::new(1, 1, 0)).is_empty());
    i.running = Some(i.next.clone());
    assert!(handoff(&dir.0, &i.key, &current, |_, _| i.confirm()).0);
    i.next = dir.0.join("b");
    i.set_automatic(true).unwrap();
    stage(&i, &pair, "1.2.0", false);
    let mut calls = vec![];
    assert_eq!(
        handoff(&dir.0, &i.key, &current, |app, recovery| {
            calls.push((app.to_owned(), recovery));
            Ok(()) // trial exits without confirmation
        }),
        (true, true)
    );
    assert_eq!(
        calls,
        [(dir.0.join("b/app"), false), (dir.0.join("a/app"), true)]
    );
    assert!(i.next.join("trying").is_file());
    assert_eq!(candidates(&dir.0, &i.key, &current).len(), 1);
    stage(&i, &pair, "1.2.0", true);
    i.running = Some(i.next.clone());
    assert_eq!(
        handoff(&dir.0, &i.key, &current, |_, _| i.confirm()),
        (true, false)
    );
    assert_eq!(
        fs::read_to_string(dir.0.join("state.json")).unwrap(),
        "unchanged"
    );
}

#[test]
#[ignore = "run after packaging with a disposable signing key"]
fn verify_release_artifact() {
    let dir = Temp::new();
    let dist = PathBuf::from(std::env::var_os("OVERLAY_FIXTURE_DIR").unwrap());
    let key = STANDARD
        .decode(fs::read_to_string(dist.join("test.pub")).unwrap().trim())
        .unwrap()
        .try_into()
        .unwrap();
    let release =
        Release::verify(&fs::read(dist.join("overlay-update.json")).unwrap(), &key).unwrap();
    let file = File::open(dist.join(format!(
        "poe2_overlay-v{}-windows-x86_64.zip",
        release.version
    )))
    .unwrap();
    release.extract(file, &dir.0.join("app")).unwrap();
}
