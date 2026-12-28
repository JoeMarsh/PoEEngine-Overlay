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

## Profile transfer
The extension popup can copy its active PoB2 code for manual import in the overlay.
Each app retains its own saved gear. A local equip change does not update the other app.
The overlay also has an experimental loopback listener in trade_sync.rs, disabled by default.
It exposes health, profile snapshot and profile merge routes. The extension does not
use this listener for automatic syncing.

## Phase 2 & Phase 3 Hooks
- **Client.txt watcher** reads up to 256 KiB at startup to recover the last
  zone without replaying level changes. New `Generating level N area "ID"` and
  `You have entered <Area>` lines update the campaign view and automatic combat
  tier. New `is now level N` lines update the selected build.
  `campaign_log.rs` interprets English system notifications. Use only the Weapon
  Set line of a two-line book award. The location and previous area distinguish
  hand-ins. Login, log changes and truncation reset the matching context.
  `PersistedData.logged_rewards` keeps a set per build ID (empty for guest),
  separate from imports. A new match emits `campaign-progress` with that ID
  and its reward set so the UI can ignore updates for other builds.
- **Campaign** uses `ui/campaign.json` in the watcher and WebView. The first
  zone of each objective sets its act and default location. Other zones surface
  the same objective for prerequisites and turn-ins. Keep objective IDs stable
  when editing the catalog because local progress is keyed by build and ID.
  `pob_import.rs` maps allocated quest nodes on the active 1.0 spec to
  `campaignRewards`. The client merges that list with manual checks and
  exclusions per build. **Use auto** removes only the chosen local overrides.
  Flag entries that have no automatic source with `manualOnly` in the catalog
  to exclude them from this review. When adding tree versions, verify node IDs against
  that version’s `TreeData/<version>/tree.json` before enabling import.
- **Advanced copy.** The default shortcut belongs to PoE2. A Ctrl+Alt+C press
  arms one read of a fresh clipboard entry while PoE2 is in front. The sequence
  must change and settle within 350 ms. Under the clipboard lock, verify the
  sequence and game again. A null owner window is valid on Windows. Reject an
  owner window whose process is unknown or differs from the foreground game.
  The optional extra button uses a Windows low-level input hook for the selected
  device while PoE2 is in front. It checks the process and window title before
  sending one fixed Ctrl+Alt+C per physical press. Repeats, modified presses
  and injected presses cannot trigger a copy.
- **Manual tooltip OCR.** A hotkey press captures a single GDI region near the
  pointer. Windows OCR reads the cropped tooltip. The recognizer checks the
  base, class and visible stats before scoring. A manual advanced copy provides
  affix metadata that a screenshot may omit.
