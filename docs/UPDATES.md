# Portable Windows updates

## Using and recovering the overlay

Use a private, writable Windows folder. Extract the full ZIP and launch the original
`poe2_overlay.exe`, even after updating. A shortcut should point to this file.
The launcher remains the original version. **Characters & Settings → Overlay**
shows the version actually running. The update service never looks for a game
process. Background updates never interrupt a running overlay.

* Automatic checking starts about one minute after the main UI initializes and
  repeats every six hours. The checkbox takes effect immediately, independently
  of **Save Settings**. Turning it off cancels an automatic download and prevents
  pending automatic activation. **Check for updates** requests a check, download
  and next-launch activation even with automatic checks off.
* When the green **Update ready** badge appears, click it to open settings.
  **Check for updates** changes to **Restart to update**. Select it to recheck
  the signed files and restart just the Overlay, or keep playing and let the
  update take effect on the next launch. If verification fails, the current
  Overlay stays open. Use **Retry update** to download a fresh copy.
* Keep the original filename and folder layout. If the Overlay closes but does
  not reopen within 30 seconds, launch the original `poe2_overlay.exe` manually.
* A failed or interrupted download leaves the current app usable. Retry manually
  or wait for the next check. Free space must cover the existing files, the
  downloaded ZIP and the extracted replacement. A read-only folder prevents updates.
* The launcher checks the installed inventory before each launch. A new copy
  must render its initial state and register its UI controls before it is marked
  ready. If it exits first, the launcher falls back to the last verified copy
  or the original EXE. A failed trial stays skipped until **Retry update** or a
  newer version arrives. If a trial hangs, close it and reopen the original EXE.
* For a problem after startup, close the overlay. Rename the affected folder
  under `.poe2-updates` (look at the version in `a/release.json` or
  `b/release.json`) to a name other than `a` or `b`. To return to the original
  build, rename the whole `.poe2-updates` folder. This also resets the update
  preference. Disable automatic checks before the first minute to stay on that
  version. Alternatively extract a trusted current ZIP into a fresh folder.
* Profiles, settings and economy data stay in `%APPDATA%\PoEEngine-Overlay`.
  The updater never writes there. Back up that directory before a manual downgrade.
  Future data migrations must remain compatible with the fallback build.

## Release setup

The portable updater uses a project-owned Ed25519 key. No Windows signing
certificate, SignTool, Microsoft account or paid signing service is required
for this update mechanism. Windows may still warn about or block an unsigned
executable. The first download needs a trusted source.

The launcher embeds the project public key from `src-tauri/updater.pub` at
compile time. Keep that pin stable across releases. Without a valid pin,
local builds do no update networking or handoff. Tag signing fails closed.
The first configured build must be distributed manually to existing users.
Coordinate setup **before the next automatic ecosystem release**.

1. Review the **public** pin (one line of base64, 32 decoded bytes) before
   building. Keep the existing private key outside all repos, build trees
   and logs. Make an independently recoverable encrypted backup before shipping.
   A copy of a Windows DPAPI file alone may become unusable if the original
   Windows profile or machine is lost.
2. The GitHub Actions environment secret `OVERLAY_SIGNING_KEY` in
   `overlay-release` expects base64-encoded PKCS#8 DER. For a DPAPI-protected
   key, unprotect it in memory under the owning Windows account and transfer
   the base64 value through secure stdin. Never upload the DPAPI blob or
   put the key in command arguments, console output or a plaintext file.
3. Use **Selected branches and tags** on `overlay-release`. Allow trusted
   `v*` tags and protect tag creation, updates and deletion. The validation
   workflow also needs an explicit **branch** rule for protected `main`
   while it runs. That rule lets other workflows on main request this
   environment too. Review workflow changes and the signing script, and
   consider required reviewers. Remove the branch rule after validation
   to return to a tags-only environment. Review the engine revision and build
   inputs before approving releases.
4. Once the workflow and public key are on the default branch, open
   **Actions → Validate Overlay signing key → Run workflow** and select
   **main**. Check that the `validate` job actually ran and passed. A skipped
   job proves nothing. This manual workflow has read-only repository access.
   Only its last step receives the secret. It uses the release signer's key
   loader, signs a fresh random challenge in memory and verifies it with
   Web Crypto using the pinned public key. It accepts no payload input,
   builds no executable and uploads nothing. A missing secret, malformed
   key, unconfigured pin or mismatch fails validation. Check the environment
   and pin before replacing any key.
5. Use a new stable `vMAJOR.MINOR.PATCH` matching Cargo and Tauri. The Windows job
   builds, packages, signs with an in-memory test key and exercises the Rust
   verifier. Only the EXE, ZIP and checksums cross to the clean publishing job.
   For an authorized release it re-reads the archive and signs the inventory with the secret
   scoped to one step. The signer checks the tag and public pin. Publication
   creates a new release. Never replace a signed version in place.
6. Check the three public assets (ZIP, SHA256SUMS.txt and overlay-update.json)
   and exercise a real upgrade between two configured
   versions on an isolated Windows machine before broad rollout. The inventory
   signature authenticates updater content. It does not provide Windows Authenticode
   or establish trust in the initial manually downloaded launcher. If the key is
   lost or compromised, stop releases and distribute a trusted replacement
   launcher with a new pin out of band. Existing launchers retain their original key.

## Cloud sync and release triggers

* **Build and Release Windows Overlay** tests and builds on a manual run.
  Leave `sync_commit` empty. Manual builds use a disposable signing key.
  A normal push of a matching `v*` tag still starts a release.
* **Sync Catalogs from PoE Engine** can write to the repository. Run it from
  `main` only. It ignores changes to export timestamps alone and preserves
  the web sync's provenance. If catalog contents, engine version or source
  commits change, or a release is forced, it bumps the version, tests the
  updated tree and commits the lockfile with the catalogs. With `auto_tag`
  off it still pushes the commit to main, without releasing.
* With `auto_tag` on, the sync bot pushes main and the annotated tag atomically.
  GitHub [suppresses follow-on push workflows for its built-in token](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow).
  A separate job uses `actions: write` to dispatch `release.yml` at that tag
  with the exact commit ID. The release checks the bot identity, tag version
  and commit and builds against the engine commit recorded in the tagged
  `data/sync_state.json`. No personal token is needed. The workflow must exist
  on the default branch and at the tag. Repository rules must permit the bot's
  main and tag pushes and the dispatcher’s Actions access.
* Dispatch success only confirms the request. Check the separate release run,
  including the protected `publish` job. If dispatch failed after the push,
  check whether the release run already exists. Retry just the failed dispatch
  job if needed. If the build failed, rerun the failed release jobs for that
  tag. Avoid forcing another version bump or moving a tag to retry.

## Bundle contract

The ZIP root contains `poe2_overlay.exe`, README.md, LICENSE, NOTICE, PRIVACY.md
and the required `resources/pob/` tree. Use the complete ZIP for a manual install.
The standalone executable in the build artifact is used for checksum verification.
After a clean build, `scripts/stage_pob.py` stages the pinned PoB2 sources, DLLs,
worker, comparison script, license and revision. Packaging checks for the required
files and the signed inventory covers every file in the ZIP. Load immutable
resources relative to the **running** executable. Store mutable files outside
that tree. The updater never fetches individual scripts.

The updater requests [GitHub's latest release asset](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases)
`overlay-update.json` over HTTPS. The envelope contains the exact UTF-8 JSON
payload string and a base64 Ed25519 signature over those bytes. The signed target
is `JoeMarsh/PoEEngine-Overlay/windows-x86_64/v1`. The client derives the asset
path from the stable version, accepts only newer versions, and checks byte size
and SHA-256 before parsing the ZIP. Each file has a signed base64 SHA-256 digest.
Only listed files can be created, with Windows path restrictions, no links and
no unexpected files at launch. Limits are 4 MiB of metadata, 512 MiB compressed,
1 GiB expanded and 20,000 files.

The original launcher owns a per-copy lock and waits for the selected process.
Only a complete verified staging directory can move into an inactive slot.
The trial marker is consumed before spawning. A crash before confirmation cannot
cause a repeated trial. The local trust boundary assumes a private folder and OS
account. An attacker able to replace the launcher itself is outside this model.
The client cannot detect a server withholding new releases.

## Local verification without a release secret

From the repository root with Windows PowerShell 7, Python 3.12+, Node 22+ and
the sibling Rust dependencies available, use a fresh output directory. The
vendor checkout must match the revision pinned in `scripts/stage_pob.py`.

```powershell
node --test scripts/test_sign_update.mjs scripts/test_update_badge.mjs scripts/test_campaign.mjs scripts/test_card.mjs
python -B -m unittest scripts.test_stage_catalogs
Push-Location src-tauri
cargo test --release -- --test-threads=1
cargo build --release --locked
Pop-Location
python -B scripts/stage_pob.py
python scripts/package_windows.py dist --build src-tauri/target/release
node scripts/sign_update.mjs test dist
$env:OVERLAY_FIXTURE_DIR = (Resolve-Path dist).Path
cargo test --manifest-path src-tauri/Cargo.toml --release --lib verify_release_artifact -- --ignored
```

Test mode makes a fresh disposable key pair in memory and writes only the test
public key and signed inventory alongside the artifacts. Never publish that folder.
The Rust suite covers forged metadata, damaged and truncated archives, invalid paths,
unexpected files, modified resources, replay, interrupted launches, opt-out and retry.
