# PoE Engine In-Game Upgrade Overlay Architecture

## Core Design Principles
1. **Sub-millisecond native evaluation:** Directly link `poe2_paste`, `poe2_moddb`,
   `poe2_calcs`, `poe2_sim`, and `poe2_search` in Rust inside the Tauri v2 backend.
   No Python runtime, no Node.js runtime, and no local web server required for core
   evaluation.
2. **100% GGG ToS compliance:** Strictly external window overlay using Win32
   `WS_EX_NOACTIVATE` + `WS_EX_TOPMOST` + optional `WS_EX_TRANSPARENT`. No memory
   reads, no graphics hooks, no automated clicks or whispers.
3. **Zero-bloat frontend:** Vanilla HTML/CSS/JS running inside Windows WebView2
   (zero heavy bundler required; compiles fast and stays under a few MB).

## 4-Layer Verdict Pipeline

```
Clipboard Text (Ctrl+Alt+C or Ctrl+C)
        |
        v
[poe2_paste::parse_clipboard_item] (<0.1 ms)
  - Item class, rarity, base, ilvl, quality, sockets, runes
  - Exact Prefix/Suffix headers, Tier (1..N), hybrid group IDs
  - Exact open_prefixes / open_suffixes (3/3 rare, 2/2 jewel, 1/1 magic)
  - Exact roll_ranges (value, min, max, roll_pct)
  - Local weapon DPS & armour stats + global poe2_moddb::Mod list
        |
        +---> Layer 1: Active Character Upgrade + Combat Sim (evaluator.rs)
        |       - Auto-selects best candidate slot (Ring 1 vs Ring 2, Weapon 1 vs 2)
        |       - CompiledBuildDag + poe2_calcs armour DR + weapon DPS swap preview
        |       - Build-breakers: res cap drop, Spirit loss, Str/Dex/Int/Level reqs
        |       - Craft potential: empty sockets + missing quality + open affixes
        |       - Paired CRN poe2_sim Combat Sim: Survival %, Maps/hr, Boss TTK, OOM
        |
        +---> Layer 2: Saved Alts & Target Guides (alt_guide.rs)
        |       - Evaluates item against all non-active saved characters (fast DAG)
        |       - Matches uniques, weapon categories, and stat profiles vs Target Guides
        |
        +---> Layer 3: Offline Known Meta Build Scorer (meta_scorer.rs)
        |       - Loads data/meta_builds.json (archetype stat weights + meta uniques)
        |       - Scores tier quality, roll quality, synergistic mod count, and open affixes
        |       - Flags high-value off-build rares so you never vendor meta items
        |
        +---> Layer 4: Non-OAuth Price Check (price_check.rs)
                - Offline/cached poe.ninja + poe2scout lookup (uniques & bases)
                - Auto-builds Trade2 search payload from top matched meta mods (with roll buffer)
                - Generates instant B64Gzip 1-click Trade2 browser URL (matching PoEEngine-Trade)
                - Optional on-demand POST /api/trade2/search + GET /api/trade2/fetch (user-clicked,
                  rate-limit header compliant)
```

## Final Verdict Priority Rules
1. **EQUIP** if Layer 1 composite score >= +1.5% with no high-severity build-breakers
   (or **EQUIP (FIX RES/ATTR)** if strong upgrade with a fixable breaker).
2. **CRAFT** if Layer 1 uncrafted is sidegrade/slight upgrade, item is not corrupted/mirrored,
   and craft potential (quality/runes/open affixes) pushes it into an upgrade or it is a
   high-tier (T1/T2) craftable base with open affixes.
3. **KEEP FOR ALT / GUIDE** if Layer 2 finds a >= +3.0% alt upgrade or a direct Target Guide
   unique/slot fit.
4. **SELL (META VALUE)** if Layer 3 meta score >= 65/100 or Layer 4 cached price >= threshold
   (e.g. >= 5 Exalted / 0.1 Divine).
5. **VENDOR** otherwise.

## Optional Local Sync with PoEEngine-Trade
`trade_sync.rs` provides an opt-in loopback HTTP API on `127.0.0.1:<port>`
(disabled by default, secured with a local per-install shared secret header
`X-PoEEngine-Token` and strict `Origin` check for `chrome-extension://` and
`http://127.0.0.1`):
- `GET /v1/health`: returns overlay version, active build ID, and template count.
- `GET /v1/profiles`: exports active build, alts, and guides in the exact JSON
  schema used by `PoEEngine-Trade`'s `pe_trade_builds_v1` storage.
- `POST /v1/profiles/sync`: accepts pushed build profiles / guide snapshots from
  `PoEEngine-Trade` (e.g. synced from `poe.ninja` or `poeengine.com`) and updates
  the overlay immediately.
- `POST /v1/equip`: propagates a 1-click "Equipped" slot swap from the overlay
  back to the extension (or vice versa).

## Phase 2 & Phase 3 Hooks
- **Phase 2 (`Client.txt` Watcher):** Read-only tail watcher detecting
  `is now level N` and `You have entered <Area>` lines to auto-switch combat
  tier (`Campaign` / `Early Maps` / `T15 Juiced` / `Pinnacle`) and level check.
- **Phase 3 (Passive Hover OCR):** Windows Graphics Capture (`Windows.Graphics.Capture`)
  around cursor bounds -> PoE2 tooltip border crop -> WinRT `Windows.Media.Ocr` ->
  fuzzy line repair against `poe2_paste` Radix Trie -> instant passive glance card
  (with 1-key `Alt+E` still available for exact tier/roll verification).
