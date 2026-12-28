# Local PoB2 comparison lab

The Windows ZIP and Trade package include the reviewed 1.0 calculator. Keep exports, benchmarks and disposable profiles under the ignored local directories. The two-process native messaging prototype is only for comparison tests.

## Reproduce on Windows

Run these commands from the Overlay root with the engine and Trade beside it. Use 64-bit Python, the existing engine virtual environment, Node and the local Chromium for Testing installation. Set `LAB_CHROME` to an alternative Chromium for Testing executable if needed. No browser profile, native host registration, game process, clipboard, live trade search or login is required.

```powershell
npm.cmd install --prefix .local --ignore-scripts --no-audit --no-fund wasmoon@1.16.0 playwright-core@1.56.1
../Pathofexile2BuildEngine/.venv/Scripts/python -B lab/prepare.py --browser
python lab/bench.py
Push-Location src-tauri
cargo test --release --locked
cargo build --release --locked
python -B ../scripts/stage_pob.py
cargo test --release --locked overlay_bench -- --ignored
Pop-Location
Push-Location ../PoEEngine-Trade
$env:PYTHON=(Resolve-Path ../Pathofexile2BuildEngine/.venv/Scripts/python.exe).Path
npm.cmd ci --ignore-scripts
node scripts/sync-wasm.mjs --verify-only
node scripts/package-zip.mjs
node --test tests/*.test.mjs
Pop-Location
node lab/ui.cjs overlay
node lab/ui.cjs wasm
node lab/ui.cjs native
node lab/ui.cjs shared
python lab/report.py
```

Preparation stages the local 1.0 tree, Lua sources, selected runtime DLLs and notices. It copies three existing engine-generated XML files named in `prepare.py` into `.local`. If those exports are unavailable, place three complete Preview 1.0 exports in `.local/attack.xml`, `.local/spell.xml` and `.local/minion.xml`. For comparable results use the original exports. The fixture assertions assume two active ring slots, compatible amulets and a valid weapon swap. `python lab/prepare.py --refresh` refreshes generated extension code using the previously transpiled bundle. The preparation command checks the vendor commit and tracked source changes, records a tree and bundle fingerprint, and refuses a stale browser bundle on refresh. For a relevant Preview update review the fork changes first, change PREVIEW in prepare.py, run full preparation with --browser, then rerun the entire suite. Use an empty staging directory for a new revision to avoid orphaned files. The staged copies never auto-fetch new Lua or WASM.

## Overlay

The staged worker enables PoB2. Set `POE2_POB_LAB=0` to run a diagnostic session with Rust estimates only.

The card renders the Rust result immediately. An asynchronous Tauri command runs a persistent stdio child outside the UI thread, preloading the active export. A completed swap feeds the active slot decision, warnings, stat chips, score, badge, pin comparison, local equip and paired Rust simulation. Equip and pin wait until the check finishes. Verified gear edits update the active set in the local export. Older edits or unsupported swaps may require a new import. OCR, unsupported copies, other saved characters, craft advice, weakest-slot searches, guide fit, market estimates and meta scoring are separate estimates. Idle workers exit after 90–105 seconds. No helper is started when the flag is off.

## Trade

Preparation creates two ignored copies in the Trade checkout. Run the Trade package command after lab preparation to test the same browser build as the ZIP. The browser copy in `dist/pob-lab` uses an extension offscreen document with one dedicated Wasmoon worker and a second for queues over eight on systems reporting four or more logical CPUs and at least 8 GB of reported memory. The alternative in `dist/pob-native` uses two native messaging ports. Each port speaks little-endian length-prefixed UTF-8 JSON with `python -I lab/host.py --native`. The latter copy requires a registered host named `com.poeengine.preview` for direct use. The harness substitutes the OS port in its disposable service worker and runs the actual children over pipes. No registration is made.

For optional sharing, enable local Trade sync in the lab Overlay settings, restart Overlay, then use the connection section at the bottom of the generated browser popup. Enter the port and sync token from Overlay and reload the Trade tab. The token stays in trusted browser session storage. Select Browser only to disconnect and reload. The popup requests optional loopback access when pairing. Automated tests pre-grant that origin in a disposable copy. A matching export digest lets both apps share one native worker. A missing or mismatched Overlay uses the browser worker. The shared harness starts a temporary loopback server and exercises the MV3 request path with a test token, including rejection of invalid origins, tokens and build digests. It tests the attack export only.

Only full item copies in intercepted API records qualify for row checks. DOM-only rows keep estimates. The queue prefers visible rows, rechecks viewport position as capacity frees up and immediately updates each row. It caches up to 256 item and forced-slot combinations per scoring context. Build and scoring changes reset the context. Replayed or replaced listings invalidate their jobs. The worker checks XML identity across tabs. Disconnected or recycled row elements and replies from old ports cannot overwrite a current result. The browser releases idle workers after 45 seconds for the main lane and 12 seconds for the spare. Confirmed rows replace the estimated slot, DPS, EHP, overall score, value, deal and simulation in the cache. Unconfirmed rows stay below verified rows when sorted. Details and sort modes remain available. Comparison with a custom old item remains an estimate. Quick compare against an imported build uses PoB in the browser lab. Crafted variants, weakest slots, guide matches and search controls are heuristics. Combat is a paired Rust model using absolute PoB snapshots. The WASM simulation is omitted for incomplete inputs or fractional Mind over Matter, which the current interface cannot express.

## Interpretation

The reference is the local Preview Items tab. Its calculator uses the active weapon set, the imported configuration and a replacement override. The lab uses Full DPS when the baseline includes a positive Full DPS total, otherwise Combined DPS. It reports percentage changes against a freshly computed baseline. It never uses the XML's saved PlayerStat snapshot for PoB deltas. A missing required metric leaves the estimate in place.

The benchmark compares reused overrides against a newly constructed Preview calculator on the loaded build and across both runtimes. It exercises normal and advanced copies, spell and minion levels, flat damage, a conversion unique, dual rings and a crossbow. Controls reject bad XML, missing modifiers, unknown modifiers, invalid text and an incompatible forced slot. Unknown bases, non-gear, flasks, charms, jewels, inactive slots and unsupported rarities do not receive a verified swap. A structurally plausible but truncated copy can still lose information. No claim is made about server behaviour, legality of every swap, untested mechanics, another Preview revision or the official desktop release.

`lab/ui.cjs` uses isolated Chromium, synthetic listing events and local XML. HTTPS requests are intercepted with fixture responses. The overlay page invokes the release Rust test executable through a Playwright binding in place of WebView2 IPC. Trade runs the real MV3 background and content scripts. Timings use DOM mutation and the next animation frame. The frame timestamp measures a rendering opportunity. Cold timing includes worker startup and baseline calculation. App startup is excluded and build import is measured separately. See `.local` for raw JSON, screenshots and measurements.
