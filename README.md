# PoE Engine In-Game Upgrade Overlay (PoE2)

A Windows overlay for Path of Exile 2 that checks
in-game drops, vendor items, Ritual rewards, and stash items for character
upgrades, crafting paths, alt/guide fit, meta-build value, and trade pricing
locally. A quick Rust estimate appears while a bundled, pinned Path of Building 2
worker checks the active export. **PoB2 Full** uses Full DPS. **PoB2 Main** uses
Combined DPS. An unsupported copy, missing export or OCR result remains an estimate.
The first check can take several seconds. The worker exits when idle. Verified
swaps supply both snapshots to the Rust combat model. Other builds, crafting,
guides, market values and slot searches are estimates. **Mark as Equipped** changes
the local profile and its saved export for a confirmed swap. It leaves the original
file and game untouched. Reimport a fresh export if older saved gear is out of sync.

## Overlay views (Windowed Fullscreen)

1. **Compact Cursor Card (maps / vendors / Ritual):**
   - Hover an item and press **F3** or **Ctrl+Alt+C**. PoE2 copies advanced item text and the overlay checks it once. **Check clip** also checks a manually copied item.
   - In **Game & hotkeys**, **Extra copy button** defaults to **F3** for new settings. Saved choices including **None** are preserved. You can choose a different key (F2–F7, F9–F12, Mouse4 or Mouse5). Each press sends Ctrl+Alt+C once while PoE2 is in front. Like copying by hand, this replaces the clipboard.
   - Enable **Read tooltip with OCR** for a single screenshot per press without changing the clipboard. OCR can miss hidden modifiers. Neither method scans passively. See [GGG’s overlay rules](https://www.pathofexile.com/developer/docs).
   - Displays 4-layer verdict, DPS/EHP + Combat Sim deltas, Prefix/Suffix Tier badges and roll bars, a **1-line craft hint + Craft Plan** button, **Pin-to-Compare** for 2 hovered items side-by-side, **Pin** lock-in-place, safe-corridor auto-dismiss, and 1-click **Mark as Equipped** local slot update.
2. **Collapsible Hub Drawer (hideout / stash, matching Trade Copilot layout) with 4 tabs:**
   - **Weakest Slots:** Ranks equipped gear from weakest to strongest with both **Buy** (opens pre-filled B64Gzip weighted-sum Trade2 search in Chrome for Trade Copilot) and **Craft** (step-by-step from-scratch crafting plan for that slot, plus Finish for unfinished equipped rares).
   - **Craft Guide:** Opens from a hovered item (`Craft Plan`) or any slot in Weakest Slots. Shows visual 3 Prefix / 3 Suffix slots (2P/2S for Rare Jewels), guaranteed Quality + Rune/Soul Core gains, step-by-step PoE2 crafting path (Essence, Omen + Exalt, Desecrate, Fracture, Omen of Whittling / Recombinate, or Stop) powered by real extracted PoE2 mod pools + ilvl hit odds (`data/craft_pools.json`), and a Craft vs Buy sanity check.
   - **Loot Filter** generates a local PoE2 filter from a character, a target build, or both.
   - **Characters & Settings:** Active build + saved alts, Target Guides, local PoB2 XML folder scanner + auto-watch (checking both `Documents` and `OneDrive\Documents`), `pobb.in` / live `poe.ninja` WebView2 character import + 1-click Refresh, Ctrl+Alt+C checks, optional copy and OCR shortcuts, live `Client.txt` watcher status (with Steam `libraryfolders.vdf` auto-discovery), economy cache refresh, and an experimental local profile bridge. To use the same gear in both apps, select **Copy PoB2 for overlay** in the Trade Copilot popup, then paste the code into **Import** in the overlay.

3. **Campaign** shows permanent bonuses and unlocks for Acts 1–6. Leave **Follow zone** checked to put the last detected zone first. Pick any act to browse its objectives manually. Check a reward after claiming it, then use **Hide completed** to see what’s left. Linked zones share a checkmark.

Campaign marks up to 16 bonuses as **Imported** from the active PoB2 1.0 passive tree. This works with share codes, XML, pobb.in and poe.ninja. A saved share code is enough to recover progress when you open the overlay. For an older XML import, refresh the linked file or import the XML again.

**Client.txt** marks new English reward messages while the overlay is running, even when Campaign is closed. It recognizes 16 permanent stat bonuses and matches the two-point Weapon Set notification to one of 12 campaign books by location. Use a book where you get it. In town the overlay also checks where you just came from. A saved book used elsewhere can be missed or attributed to the wrong quest. Check trials, benches and any other unconfirmed unlocks by hand.

Select the build you are playing. Changing characters in game does not switch builds in the overlay. When the log gives a character name, the overlay checks it against the poe.ninja character or build name. Without a known name, the selected build receives the book. With no imported build the overlay uses a separate guest checklist.

Refreshing a character changes a **Client.txt** mark to **Imported** when the passive tree confirms it. Each reward counts once. The log remains a fallback if a later import omits the reward. You can correct either kind of mark by hand. Corrections stay local to the build and never affect its calculations.

Existing manual selections survive upgrades. To switch them to automatic tracking, refresh the character and open **Campaign → Use auto**. Review the changes across all acts, then choose **Apply**. The overlay preselects only rewards already confirmed by the import or log. Selecting an unmatched check removes its manual mark until a matching reward appears. **Select all** includes these unmatched checks. Manual-only unlocks such as benches and trials stay untouched. **Use auto** is disabled when the current checklist has no eligible manual changes.

The offline [campaign catalog](ui/campaign.json) uses PoE2 1.0 area names and quest bonuses from the build engine’s Path of Building data. The [campaign reward guide](https://goffmeta.com/poe-2/guides/campaign-permanent-rewards), [quest bonus reference](https://allthings.how/path-of-exile-2-permanent-quest-bonuses/) and [PoE2DB act data](https://poe2db.tw/us/Act_4) were used to check the routes. The checklist covers campaign rewards and services, excluding endgame Expedition boons and Atlas progression.

## Link a poe.ninja character

1. In **Characters & Settings**, paste a full poe.ninja character link and select **Import & Sync**. A pasted PoB code alone has no link to refresh.
2. Select **↻** beside the active build or **Refresh & Sync** beside any linked character to update it. The Overlay requests one refresh and waits for the export. This runs only on your click.
3. The Overlay collects the export automatically. If poe.ninja actually asks you to sign in, use its Overlay window. Sync resumes there after sign-in. A Chrome sign-in may not carry over to WebView2.

On cooldown or pages without a refresh control, the Overlay can sync the last available export and labels it accordingly. Sync replaces local equipment edits with the site's exported gear. Closing the window before capture cancels the request. A failed refresh keeps the previous profile.

## Generate a loot filter (Experimental)

Selecting this filter replaces your usual highlights and sounds in PoE2. It has no price-based alerts. Keep your regular filter available. Saving the file leaves the active filter unchanged.

1. Open **Hub → Loot Filter**. Pick a character and/or a Target Guide or saved profile. Set either selector to **None** to use just the other source. These selections leave your active character unchanged.
2. Review the matching bases and expand **View filter text** to inspect the [PoE2 rules](https://www.pathofexile.com/item-filter/about). Gold marks target bases, including overlaps. Cyan marks other equipped bases. Both match any rarity, so check rolls and unique names separately. The optional green highlights cover rare weapons and armour of the same type and subtype with an equal or higher base level requirement.
3. Select **Save .filter**. The overlay writes a new file under `Documents\My Games\Path of Exile 2` and numbers additional copies. Choose the file in **Options → Game → Item Filter** in PoE2. It runs independently of other filters. Generate a new file after changing gear or builds.

All drops remain visible by default. In areas of level 65 or higher, the optional hiding rule removes unmatched normal and magic helmets, body armour, gloves and boots with drop level below 55, zero quality and no sockets. The preview flags unrecognized gear and disables hiding until those slots can be matched. Flasks and charms are excluded from gear matching.

## 4-Layer Verdict + Non-OAuth Price Check

1. **Active Character Upgrade + Combat Sim:** Directly links `poe2_paste`, `poe2_moddb`, `poe2_calcs`, `poe2_sim`, and `poe2_search` natively for `< 1 ms` evaluation and paired CRN Combat Sim (Map Survival %, Maps/hr, Boss TTK, Mana Uptime / OOM).
2. **Saved Alts & Target Guide Match:** Evaluates every drop against saved alts and Target Guides so upgrades for other characters are never vendored.
3. **Offline Known Meta Build + Stat-Weight Scoring:** Compact offline `data/meta_builds.json` archetype stat-weight catalog exported from public `poeengine.com` builds (`scripts/export_meta_builds.py`) flags high-value off-build meta rares and uniques.
4. **Non-OAuth Price Check:** Cached `poe2scout` / `poe.ninja` prices (Uniques, Currencies, Runes, Soul Cores, Uncut Gems, Essences, Omens) plus on-demand rate-limit-compliant `pathofexile.com/api/trade2` search auto-checking the top matched meta mods, and 1-click B64Gzip Trade2 links.

## Game Awareness

- **Read-only `Client.txt` Watcher:** Auto-discovers PoE2 `Client.txt` across Steam and standalone installs, detects level-ups, and switches Combat Sim tiers automatically by zone (Hideout / Campaign / Early Maps / T15 Juiced / Pinnacle).

## Portable Windows updates

Extract the full Windows x86_64 ZIP from [GitHub Releases](https://github.com/JoeMarsh/PoEEngine-Overlay/releases)
into a writable folder of your own. Always start the original `poe2_overlay.exe`.
Versions through v0.1.1 need one manual upgrade to a release with a configured update key.

Signed builds check GitHub a minute after startup and every six hours while open.
They download and verify the full portable app in the background. Select the green
**Update ready** badge to open settings, then choose **Restart to update**
when convenient. You can also wait until the next launch. There is no forced restart.
Under **Characters & Settings → Overlay**, check the running version, disable
automatic downloads or choose **Check for updates** to check and stage one now.
See [signing and recovery](docs/UPDATES.md).

## Building & Running Locally

Requires current stable Rust (MSVC toolchain, minimum 1.89), Windows WebView2 runtime, and a sibling checkout
of `Pathofexile2BuildEngine` at `../Pathofexile2BuildEngine`.

```powershell
# Test the card and offline campaign checklist with Node.js
node --test scripts/test_card.mjs scripts/test_campaign.mjs scripts/test_ninja_import.mjs

# Run full Rust unit, 4-layer verdict, Craft Guide, Client.txt, OCR, and <1 ms latency tests
cd src-tauri
cargo test --release -- --nocapture

# Build release executable (src-tauri/target/release/poe2_overlay.exe)
cargo build --release --locked
cd ..
# Python 3.12+ and the reviewed vendor checkout pinned by scripts/stage_pob.py
python -B scripts/stage_pob.py
python -B scripts/package_windows.py dist --build src-tauri/target/release
```

To regenerate offline catalogs:

```powershell
python scripts/export_meta_builds.py --input path/to/builds_index.json --output data/meta_builds.json
python scripts/export_craft_pools.py --input ../Pathofexile2BuildEngine/vendor/PathOfBuilding-PoE2/src/Data/ModItem.lua --output data/craft_pools.json
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE)
for attribution details and [PRIVACY.md](PRIVACY.md) for GGG ToS safety details.
