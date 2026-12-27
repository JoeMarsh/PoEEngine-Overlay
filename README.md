# PoE Engine In-Game Upgrade Overlay (PoE2)

A lightweight, 100% GGG ToS-safe Windows overlay for Path of Exile 2 that checks
in-game drops, vendor items, Ritual rewards, and stash items for character
upgrades, crafting paths, alt/guide fit, meta-build value, and trade pricing
in under 1 ms locally.

## Two-Part UI (Windowed Fullscreen, WS_EX_NOACTIVATE)

1. **Compact Cursor Card (maps / vendors / Ritual):**
   - 1-key exact `Ctrl+Alt+C` check (`Alt+E` or `Mouse4`/`Mouse5`, restores previous clipboard).
   - Optional passive **Hover OCR** mode (see-through Windows screen capture via transient `WDA_EXCLUDEFROMCAPTURE` + built-in WinRT `Windows.Media.Ocr`) for zero-keypress glances without hiding the overlay from screenshots.
   - Displays 4-layer verdict, DPS/EHP + Combat Sim deltas, Prefix/Suffix Tier badges and roll bars, a **1-line craft hint + Craft Plan** button, **Pin-to-Compare** for 2 hovered items side-by-side, **Pin** lock-in-place, safe-corridor auto-dismiss, and 1-click **Mark as Equipped** local slot update.
2. **Collapsible Hub Drawer (hideout / stash, matching Trade Copilot layout) with 3 tabs:**
   - **Weakest Slots:** Ranks equipped gear from weakest to strongest with both **Buy** (opens pre-filled B64Gzip weighted-sum Trade2 search in Chrome for Trade Copilot) and **Craft** (step-by-step from-scratch crafting plan for that slot, plus Finish for unfinished equipped rares).
   - **Craft Guide:** Opens from a hovered item (`Craft Plan`) or any slot in Weakest Slots. Shows visual 3 Prefix / 3 Suffix slots (2P/2S for Rare Jewels), guaranteed Quality + Rune/Soul Core gains, step-by-step PoE2 crafting path (Essence, Omen + Exalt, Desecrate, Fracture, Omen of Whittling / Recombinate, or Stop) powered by real extracted PoE2 mod pools + ilvl hit odds (`data/craft_pools.json`), and a Craft vs Buy sanity check.
   - **Characters & Settings:** Active build + saved alts, Target Guides, local PoB2 XML folder scanner + auto-watch (checking both `Documents` and `OneDrive\Documents`), `pobb.in` / live `poe.ninja` WebView2 character import + 1-click Refresh, Hover OCR toggle, Keyboard + `Mouse4`/`Mouse5` hotkeys, live `Client.txt` watcher status (with Steam `libraryfolders.vdf` auto-discovery), economy cache refresh, and optional local sync bridge (`127.0.0.1`) with `PoEEngine-Trade`.

## 4-Layer Verdict + Non-OAuth Price Check

1. **Active Character Upgrade + Combat Sim:** Directly links `poe2_paste`, `poe2_moddb`, `poe2_calcs`, `poe2_sim`, and `poe2_search` natively for `< 1 ms` evaluation and paired CRN Combat Sim (Map Survival %, Maps/hr, Boss TTK, Mana Uptime / OOM).
2. **Saved Alts & Target Guide Match:** Evaluates every drop against saved alts and Target Guides so upgrades for other characters are never vendored.
3. **Offline Known Meta Build + Stat-Weight Scoring:** Compact offline `data/meta_builds.json` archetype stat-weight catalog exported from public `poeengine.com` builds (`scripts/export_meta_builds.py`) flags high-value off-build meta rares and uniques.
4. **Non-OAuth Price Check:** Cached `poe2scout` / `poe.ninja` prices (Uniques, Currencies, Runes, Soul Cores, Uncut Gems, Essences, Omens) plus on-demand rate-limit-compliant `pathofexile.com/api/trade2` search auto-checking the top matched meta mods, and 1-click B64Gzip Trade2 links.

## Game Awareness

- **Read-only `Client.txt` Watcher:** Auto-discovers PoE2 `Client.txt` across Steam and standalone installs, detects level-ups, and switches Combat Sim tiers automatically by zone (Hideout / Campaign / Early Maps / T15 Juiced / Pinnacle).

## Building & Running Locally

Requires Rust (MSVC toolchain), Windows WebView2 runtime, and a sibling checkout
of `Pathofexile2BuildEngine` at `../Pathofexile2BuildEngine`.

```powershell
# Run full Rust unit, 4-layer verdict, Craft Guide, Client.txt, OCR, and <1 ms latency tests
cd src-tauri
cargo test --release -- --nocapture

# Build release executable (src-tauri/target/release/poe2_overlay.exe)
cargo build --release
```

To regenerate offline catalogs:

```powershell
python scripts/export_meta_builds.py --input path/to/builds_index.json --output data/meta_builds.json
python scripts/export_craft_pools.py --input ../Pathofexile2BuildEngine/vendor/PathOfBuilding-PoE2/src/Data/ModItem.lua --output data/craft_pools.json
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE)
for attribution details and [PRIVACY.md](PRIVACY.md) for GGG ToS safety details.
