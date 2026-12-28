//! Hub Drawer Tab 2: PoE2 Craft Guide Engine.
//! Uses real extracted PoE2 mod pools, weights, and minimum ilvl thresholds (`data/craft_pools.json`
//! exported from PoB2 `ModItem.lua`) to generate:
//! - Visual 3 Prefix / 3 Suffix (or 2P/2S Jewel) slot breakdown
//! - Guaranteed Quality + Rune / Soul Core gain simulation
//! - Step-by-step PoE2 crafting path (Essence, Omen + Exalt/Chaos/Annul, Desecrate, Fracture/Recombinate, or Stop)
//! - Real ilvl-filtered slam hit odds (%)
//! - Craft vs Buy sanity check with direct Trade2 link.

use std::collections::HashMap;

use poe2_paste::{
    parse_clipboard_item, AffixSlot, ItemRarity, ModLineSource, ParsedItem, TemplateTable,
};
use serde::{Deserialize, Serialize};

use crate::evaluator::{evaluate_active_character, infer_trade_category, round1};
use crate::meta_scorer::score_meta_value;
use crate::models::{CharacterProfile, MetaCatalog, TargetGuide};
use crate::price_check::{build_trade2_price_query, EconomyCache};
use crate::weakest_slots::{build_slot_upgrade_buy_url, SlotMetrics};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CraftPoolModGroup {
    pub group: String,
    pub best_text: String,
    pub best_affix: String,
    pub tier_count: u8,
    pub min_ilvl_t1: u16,
    pub min_ilvl_t2: u16,
    pub total_weight: u32,
    pub top2_weight: u32,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CraftCategoryPool {
    #[serde(default)]
    pub prefix: Vec<CraftPoolModGroup>,
    #[serde(default)]
    pub suffix: Vec<CraftPoolModGroup>,
    #[serde(default = "default_ilvl")]
    pub recommended_ilvl: u16,
}

fn default_ilvl() -> u16 {
    82
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CraftPoolsCatalog {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub categories: HashMap<String, CraftCategoryPool>,
}

pub fn load_embedded_craft_pools() -> CraftPoolsCatalog {
    const RAW: &str = include_str!("../../data/craft_pools.json");
    serde_json::from_str(RAW).unwrap_or_default()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AffixSlotDisplay {
    pub index: u8,
    pub side: String,   // prefix | suffix
    pub status: String, // filled | open | fractured | desecrated | unknown
    pub affix_name: String,
    pub line: String,
    pub tier: Option<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModHitOddsRow {
    pub side: String, // prefix | suffix
    pub group: String,
    pub target_text: String,
    pub min_ilvl_t1: u16,
    pub ilvl_unlocked: bool,
    pub any_tier_hit_pct: f64,
    pub top2_tier_hit_pct: f64,
    pub essence_hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CraftStep {
    pub step_num: u8,
    pub action: String, // Quality/Runes | Essence | Omen + Exalt | Desecrate | Fracture | Annul/Whittle | Recombinate | Stop
    pub title: String,
    pub detail: String,
    pub est_cost: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CraftPlan {
    pub mode: String, // item | scratch
    pub title: String,
    pub slot_label: String,
    pub category: String,
    pub base_recommendation: String,
    pub item_level: u16,
    pub recommended_ilvl: u16,
    pub ilvl_warning: Option<String>,
    pub craftable: bool,
    pub craft_verdict: String, // FINISH_CRAFT | START_SCRATCH | GUARANTEE_ONLY | STOP_AND_SELL | STOP_AND_BUY | UNCRAFTABLE
    pub one_line_hint: String,
    pub max_per_side: u8,
    pub prefixes: Vec<AffixSlotDisplay>,
    pub suffixes: Vec<AffixSlotDisplay>,
    pub guaranteed_gain_summary: Option<String>,
    pub guaranteed_dps_delta: f64,
    pub guaranteed_ehp_delta: f64,
    pub steps: Vec<CraftStep>,
    pub target_hit_odds: Vec<ModHitOddsRow>,
    pub est_craft_cost_label: String,
    pub buy_vs_craft_verdict: String,
    pub compare_buy_url: String,
}

fn essence_for_group(group: &str, tags: &[String]) -> Option<&'static str> {
    let g = group.to_ascii_lowercase();
    if g.contains("life") {
        Some("Essence of the Body (guarantees Life)")
    } else if g.contains("energyshield") || g.contains("defence") {
        Some("Essence of Enhancement (guarantees Defences)")
    } else if g.contains("fireresist") {
        Some("Essence of Flames (guarantees Fire Res)")
    } else if g.contains("coldresist") {
        Some("Essence of Ice (guarantees Cold Res)")
    } else if g.contains("lightningresist") {
        Some("Essence of Electricity (guarantees Lightning Res)")
    } else if g.contains("chaosresist") {
        Some("Essence of Ruin (guarantees Chaos Res)")
    } else if g.contains("movement") {
        Some("Essence of Haste (Speed tag)")
    } else if g.contains("physical") || tags.iter().any(|t| t == "physical") {
        Some("Essence of Battle / Abrasion (Physical)")
    } else if g.contains("attackspeed") || g.contains("castspeed") {
        Some("Essence of Haste (Attack / Cast Speed)")
    } else if g.contains("spell") {
        Some("Essence of Sorcery (Caster / Spell)")
    } else if g.contains("strength") || g.contains("dexterity") || g.contains("intelligence") {
        Some("Essence of the Infinite (Attributes)")
    } else {
        None
    }
}

fn is_desirable_for_build(grp: &CraftPoolModGroup, profile: Option<&CharacterProfile>) -> bool {
    let g = grp.group.to_ascii_lowercase();
    let is_es = profile
        .map(|p| p.stats.energy_shield > p.stats.life * 0.45)
        .unwrap_or(false);
    let is_spell = profile.map(|p| p.stats.is_spell != 0).unwrap_or(false);

    if g.contains("movementvelocity") || g.contains("movementspeed") {
        return true;
    }
    if g.contains("fireresist")
        || g.contains("coldresist")
        || g.contains("lightningresist")
        || g.contains("chaosresist")
        || g.contains("allresist")
    {
        return true;
    }
    if !is_es && g.contains("increasedlife") {
        return true;
    }
    if is_es && (g.contains("energyshield") || g.contains("defences")) {
        return true;
    }
    if g.contains("spirit") || g.contains("gemlevel") || g.contains("skilllevel") {
        return true;
    }
    if is_spell {
        if g.contains("spelldamage")
            || g.contains("castspeed")
            || g.contains("spellcritical")
            || g.contains("manaregen")
        {
            return true;
        }
    } else if g.contains("localphysical")
        || g.contains("physicaldamage")
        || g.contains("attackspeed")
        || g.contains("criticalstrike")
        || g.contains("addedlightning")
        || g.contains("addedcold")
        || g.contains("addedfire")
    {
        return true;
    }
    false
}

fn compute_pool_hit_odds(
    pool: &CraftCategoryPool,
    side: &str,
    item_ilvl: u16,
    existing_lines_lower: &[String],
    profile: Option<&CharacterProfile>,
) -> Vec<ModHitOddsRow> {
    let groups = if side == "prefix" {
        &pool.prefix
    } else {
        &pool.suffix
    };
    if item_ilvl == 0 { return Vec::new(); }

    // Exclude groups already present on the item (approximate match by stat keywords)
    let available: Vec<&CraftPoolModGroup> = groups
        .iter()
        .filter(|g| {
            let affix_low = g.best_affix.to_ascii_lowercase();
            let text_low = g.best_text.to_ascii_lowercase();
            let already = existing_lines_lower.iter().any(|el| {
                (!affix_low.is_empty() && el.contains(&affix_low))
                    || (text_low.contains("fire resistance") && el.contains("fire resistance"))
                    || (text_low.contains("cold resistance") && el.contains("cold resistance"))
                    || (text_low.contains("lightning resistance") && el.contains("lightning resistance"))
                    || (text_low.contains("chaos resistance") && el.contains("chaos resistance"))
                    || (text_low.contains("maximum life") && el.contains("maximum life"))
                    || (text_low.contains("movement speed") && el.contains("movement speed"))
            });
            !already
        })
        .collect();

    let total_w: f64 = available
        .iter()
        .map(|g| g.total_weight as f64)
        .sum::<f64>()
        .max(1.0);

    let mut rows: Vec<(bool, ModHitOddsRow)> = available
        .iter()
        .map(|g| {
            let any_pct = round1((g.total_weight as f64 / total_w) * 100.0);
            let unlocked = item_ilvl >= g.min_ilvl_t1;
            let top2_w = if item_ilvl >= g.min_ilvl_t2 {
                g.top2_weight as f64
            } else {
                0.0
            };
            let top2_pct = round1((top2_w / total_w) * 100.0);
            let desirable = is_desirable_for_build(g, profile);
            (
                desirable,
                ModHitOddsRow {
                    side: side.to_string(),
                    group: g.group.clone(),
                    target_text: g.best_text.clone(),
                    min_ilvl_t1: g.min_ilvl_t1,
                    ilvl_unlocked: unlocked,
                    any_tier_hit_pct: any_pct,
                    top2_tier_hit_pct: top2_pct,
                    essence_hint: essence_for_group(&g.group, &g.tags).map(|s| s.to_string()),
                },
            )
        })
        .collect();

    rows.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| {
            b.1.top2_tier_hit_pct
                .partial_cmp(&a.1.top2_tier_hit_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    rows.into_iter().take(4).map(|(_, r)| r).collect()
}

fn slots_known(item: &ParsedItem) -> bool {
    item.has_advanced_mod_info && !item.unidentified
        && item.open_prefixes.is_some() && item.open_suffixes.is_some()
        && item.prefix_count.unwrap_or_default() + item.suffix_count.unwrap_or_default() > 0
        && item.matched_lines.iter().all(|m| m.affix_slot.is_some()
            || matches!(m.source, ModLineSource::Implicit | ModLineSource::Enchant | ModLineSource::Rune))
}

fn build_affix_slot_grid(item: &ParsedItem) -> (u8, Vec<AffixSlotDisplay>, Vec<AffixSlotDisplay>) {
    let is_jewel = item.item_class.to_ascii_lowercase().contains("jewel")
        || item.item_type.to_ascii_lowercase().contains("jewel");
    let max_per_side: u8 = match item.rarity {
        ItemRarity::Magic => 1,
        ItemRarity::Rare => {
            if is_jewel {
                2
            } else {
                3
            }
        }
        _ => 3,
    };

    let mut prefixes = Vec::new();
    let mut suffixes = Vec::new();

    if slots_known(item) {
        let mut seen_p_groups = Vec::new();
        let mut seen_s_groups = Vec::new();
        for ml in &item.matched_lines {
            let Some(slot) = ml.affix_slot else {
                continue;
            };
            let gid = ml.affix_group_id.unwrap_or(u16::MAX);
            let status = match ml.source {
                ModLineSource::Fractured => "fractured",
                ModLineSource::Desecrated => "desecrated",
                _ => "filled",
            }
            .to_string();

            match slot {
                AffixSlot::Prefix => {
                    if gid != u16::MAX && seen_p_groups.contains(&gid) {
                        if let Some(last) = prefixes.last_mut() {
                            let d: &mut AffixSlotDisplay = last;
                            d.line = format!("{} + {}", d.line, ml.raw_line);
                        }
                        continue;
                    }
                    if gid != u16::MAX {
                        seen_p_groups.push(gid);
                    }
                    prefixes.push(AffixSlotDisplay {
                        index: (prefixes.len() + 1) as u8,
                        side: "prefix".to_string(),
                        status,
                        affix_name: ml.affix_name.clone(),
                        line: ml.raw_line.clone(),
                        tier: ml.tier,
                    });
                }
                AffixSlot::Suffix => {
                    if gid != u16::MAX && seen_s_groups.contains(&gid) {
                        if let Some(last) = suffixes.last_mut() {
                            let d: &mut AffixSlotDisplay = last;
                            d.line = format!("{} + {}", d.line, ml.raw_line);
                        }
                        continue;
                    }
                    if gid != u16::MAX {
                        seen_s_groups.push(gid);
                    }
                    suffixes.push(AffixSlotDisplay {
                        index: (suffixes.len() + 1) as u8,
                        side: "suffix".to_string(),
                        status,
                        affix_name: ml.affix_name.clone(),
                        line: ml.raw_line.clone(),
                        tier: ml.tier,
                    });
                }
            }
        }
        // A header without a parsed mod still occupies a slot.
        while prefixes.len() < item.prefix_count.unwrap_or_default() as usize {
            prefixes.push(AffixSlotDisplay {
                index: (prefixes.len() + 1) as u8,
                side: "prefix".to_string(),
                status: "filled".to_string(),
                affix_name: String::new(),
                line: "Unknown modifier".to_string(),
                tier: None,
            });
        }
        while prefixes.len() < max_per_side as usize {
            prefixes.push(AffixSlotDisplay {
                index: (prefixes.len() + 1) as u8,
                side: "prefix".to_string(),
                status: "open".to_string(),
                affix_name: String::new(),
                line: "Open Prefix Slot".to_string(),
                tier: None,
            });
        }
        // A header without a parsed mod still occupies a slot.
        while suffixes.len() < item.suffix_count.unwrap_or_default() as usize {
            suffixes.push(AffixSlotDisplay {
                index: (suffixes.len() + 1) as u8,
                side: "suffix".to_string(),
                status: "filled".to_string(),
                affix_name: String::new(),
                line: "Unknown modifier".to_string(),
                tier: None,
            });
        }
        while suffixes.len() < max_per_side as usize {
            suffixes.push(AffixSlotDisplay {
                index: (suffixes.len() + 1) as u8,
                side: "suffix".to_string(),
                status: "open".to_string(),
                affix_name: String::new(),
                line: "Open Suffix Slot".to_string(),
                tier: None,
            });
        }
    }
    (max_per_side, prefixes, suffixes)
}

/// Generate a crisp 1-line craft hint shown right on the Compact Cursor Card.
pub fn build_one_line_craft_hint(item: &ParsedItem, l1_craft_notes: &[String]) -> String {
    if item.corrupted || item.mirrored {
        return "Corrupted or mirrored · Cannot craft".to_string();
    }
    if item.unidentified {
        return "Identify item to see crafting options".to_string();
    }
    if matches!(item.rarity, ItemRarity::Unique | ItemRarity::Relic) {
        if !l1_craft_notes.is_empty() {
            return format!("Check {}", l1_craft_notes.join(" + "));
        }
        return "Check sockets, quality and Divine rolls".to_string();
    }
    let op = item.open_prefixes.unwrap_or(0);
    let os = item.open_suffixes.unwrap_or(0);
    let mut parts = Vec::new();
    // Open slots are already counted in the item header.
    for note in l1_craft_notes {
        if !note.contains(" open prefix") && !note.contains(" open suffix") {
            parts.push(note.as_str());
        }
    }
    if item.item_level == 0 {
        parts.push("Item level unknown");
    } else if matches!(item.rarity, ItemRarity::Normal) {
        parts.push("Normal base · No explicit mods");
    } else if !slots_known(item) {
        parts.push("Affix slots unknown");
    } else if item.item_level >= 72 {
        parts.push(match (op > 0, os > 0) {
            (true, false) => "Sinistral Exalt or Desecrate",
            (false, true) => "Dextral Exalt or Desecrate",
            (true, true) => "Exalt or Omen",
            (false, false) => "Full · Whittle or stop",
        });
    } else if parts.is_empty() {
        parts.push("Low item level");
    }
    parts.join(" · ")
}

/// Build a full PoE2 Craft Guide plan for a hovered or equipped item.
pub fn build_craft_plan_for_item(
    tbl: &TemplateTable,
    pools: &CraftPoolsCatalog,
    meta_catalog: &MetaCatalog,
    econ: &EconomyCache,
    raw_text: &str,
    profile: Option<&CharacterProfile>,
    league: &str,
    mode: &str,
) -> CraftPlan {
    let item = parse_clipboard_item(tbl, raw_text);
    let category = infer_trade_category("", &item).unwrap_or_else(|| "armour.chest".to_string());
    let pool = pools.categories.get(&category).cloned().unwrap_or_default();
    let rec_ilvl = pool.recommended_ilvl;
    let (max_per_side, prefixes, suffixes) = build_affix_slot_grid(&item);

    let l1 = profile.map(|p| evaluate_active_character(tbl, raw_text, &item, p, mode, "off", false));
    let meta = score_meta_value(tbl, &item, meta_catalog);
    let (_q, compare_buy_url, _sum, _f) =
        build_trade2_price_query(tbl, &item, &meta, league, 0.85);

    let (guaranteed_gain_summary, g_dps, g_ehp, l1_notes) = if item.corrupted || item.mirrored || item.unidentified {
        (None, 0.0, 0.0, Vec::new())
    } else if let Some(ref a) = l1 {
        if let Some(cp) = a.craft_potential.as_ref().filter(|cp| cp.modeled) {
            (
                Some(format!(
                    "{} · Overall {:+.1}% → {:+.1}% vs equipped · DPS {:+.1}% · EHP {:+.1}%",
                    cp.notes.iter().filter(|n| !n.contains(" open ")).cloned().collect::<Vec<_>>().join(" + "),
                    a.composite_pct, cp.composite_pct, cp.dps_pct, cp.ehp_pct
                )),
                round1(cp.dps_pct - a.dps_pct),
                round1(cp.ehp_pct - a.ehp_pct),
                cp.notes.clone(),
            )
        } else {
            (None, 0.0, 0.0, Vec::new())
        }
    } else {
        (None, 0.0, 0.0, Vec::new())
    };

    let craftable = !item.corrupted
        && !item.mirrored
        && !matches!(item.rarity, ItemRarity::Unique | ItemRarity::Relic);
    let incomplete = item.item_level == 0 || item.unidentified
        || (matches!(item.rarity, ItemRarity::Rare | ItemRarity::Magic) && !slots_known(&item));
    let ilvl_warning = if item.item_level == 0 {
        Some("Unknown item level".to_string())
    } else if item.item_level < 75 {
        Some(format!(
            "Item Level {} is below 75 (T1 endgame mods unlock at ilvl {}-{}). Avoid heavy Omen/Divine investment.",
            item.item_level,
            75.min(rec_ilvl),
            rec_ilvl
        ))
    } else if item.item_level > 0 && item.item_level < rec_ilvl {
        Some(format!(
            "Item Level {} (top T1 tier on {} unlocks at ilvl {}).",
            item.item_level, category, rec_ilvl
        ))
    } else {
        None
    };

    let existing_lower: Vec<String> = item
        .matched_lines
        .iter()
        .map(|m| m.raw_line.to_ascii_lowercase())
        .collect();

    let mut target_hit_odds = Vec::new();
    let (op, os) = if craftable && !incomplete {
        (item.open_prefixes.unwrap_or(0), item.open_suffixes.unwrap_or(0))
    } else {
        (0, 0)
    };
    if op > 0 {
        target_hit_odds.extend(compute_pool_hit_odds(
            &pool,
            "prefix",
            item.item_level,
            &existing_lower,
            profile,
        ));
    }
    if os > 0 {
        target_hit_odds.extend(compute_pool_hit_odds(
            &pool,
            "suffix",
            item.item_level,
            &existing_lower,
            profile,
        ));
    }

    let mut steps = Vec::new();
    let mut est_ex_cost: f64 = 0.0;

    if !craftable {
        if let Some(ref gsum) = guaranteed_gain_summary {
            steps.push(CraftStep {
                step_num: 1,
                action: "Quality/Runes".to_string(),
                title: "Apply guaranteed sockets / quality if uncorrupted".to_string(),
                detail: gsum.clone(),
                est_cost: "2-6 Ex".to_string(),
            });
        }
        steps.push(CraftStep {
            step_num: (steps.len() + 1) as u8,
            action: "Stop".to_string(),
            title: "Item is locked (Corrupted / Mirrored / Unique)".to_string(),
            detail: "Equip as-is or price-check on Trade2.".to_string(),
            est_cost: "0".to_string(),
        });
    } else {
        // Step 1: Guaranteed quality + runes
        if let Some(ref gsum) = guaranteed_gain_summary {
            if g_dps.abs() > 0.1 || g_ehp.abs() > 0.1 {
                steps.push(CraftStep {
                    step_num: 1,
                    action: "Quality/Runes".to_string(),
                    title: l1_notes.join(" + "),
                    detail: gsum.clone(),
                    est_cost: "3-8 Ex".to_string(),
                });
                est_ex_cost += 5.0;
            }
        }

        if incomplete {
            steps.push(CraftStep {
                step_num: (steps.len() + 1) as u8,
                action: "Verify".to_string(),
                title: "Check item level and affix slots".to_string(),
                detail: "Copy the identified item in PoE2 with Ctrl+Alt+C, then Check clip.".to_string(),
                est_cost: String::new(),
            });
        } else if item.item_level < 72 {
            steps.push(CraftStep {
                step_num: (steps.len() + 1) as u8,
                action: "Stop".to_string(),
                title: "Save currency for a higher-level base".to_string(),
                detail: String::new(),
                est_cost: String::new(),
            });
        } else if matches!(item.rarity, ItemRarity::Normal | ItemRarity::Magic) {
            let ess = target_hit_odds
                .first()
                .and_then(|r| r.essence_hint.as_deref())
                .unwrap_or("Greater Essence matching your main stat");
            steps.push(CraftStep {
                step_num: (steps.len() + 1) as u8,
                action: "Essence".to_string(),
                title: format!("Upgrade to Rare with {}", ess),
                detail: "Deterministic first high-value mod before spending Exalted Orbs.".to_string(),
                est_cost: "5-15 Ex".to_string(),
            });
            est_ex_cost += 10.0;
        } else {
            // Rare crafting paths based on exact Prefix/Suffix slots and T1/T2 count
            let high_t = meta.high_tier_mod_count;
            let total_mods = item.prefix_count.unwrap_or(0) + item.suffix_count.unwrap_or(0);

            if !item.fractured && high_t >= 1 && total_mods == 4 && item.item_level >= 78 {
                steps.push(CraftStep {
                    step_num: (steps.len() + 1) as u8,
                    action: "Fracture".to_string(),
                    title: "Optional: Fracturing Orb (25% lock on T1 anchor mod)".to_string(),
                    detail: "Only worth it on ilvl 78+ bases with a jackpot T1 mod (e.g. +Skills, T1 Phys %, 35% MS) before Chaos/Whittling.".to_string(),
                    est_cost: "~1-2 Div".to_string(),
                });
            }

            if op > 0 && os == 0 {
                let top_p = target_hit_odds
                    .iter()
                    .find(|r| r.side == "prefix")
                    .map(|r| format!("{} ({:.1}% any tier, {:.1}% T1-T2)", r.target_text, r.any_tier_hit_pct, r.top2_tier_hit_pct))
                    .unwrap_or_else(|| "prefix pool".to_string());
                steps.push(CraftStep {
                    step_num: (steps.len() + 1) as u8,
                    action: "Omen + Exalt".to_string(),
                    title: format!("Fill {} Open Prefix with Exalt (or Desecrate)", op),
                    detail: format!(
                        "Suffixes are full, so an Exalted Orb guarantees a Prefix. Top target: {}.",
                        top_p
                    ),
                    est_cost: "1-2 Ex".to_string(),
                });
                est_ex_cost += 2.0 * (op as f64);
            } else if os > 0 && op == 0 {
                let top_s = target_hit_odds
                    .iter()
                    .find(|r| r.side == "suffix")
                    .map(|r| format!("{} ({:.1}% any tier, {:.1}% T1-T2)", r.target_text, r.any_tier_hit_pct, r.top2_tier_hit_pct))
                    .unwrap_or_else(|| "suffix pool".to_string());
                steps.push(CraftStep {
                    step_num: (steps.len() + 1) as u8,
                    action: "Omen + Exalt".to_string(),
                    title: format!("Fill {} Open Suffix with Exalt (or Desecrate)", os),
                    detail: format!(
                        "Prefixes are full, so an Exalted Orb guarantees a Suffix. Top target: {}.",
                        top_s
                    ),
                    est_cost: "1-2 Ex".to_string(),
                });
                est_ex_cost += 2.0 * (os as f64);
            } else if op > 0 && os > 0 {
                steps.push(CraftStep {
                    step_num: (steps.len() + 1) as u8,
                    action: "Omen + Exalt".to_string(),
                    title: format!("Use Omen of Sinistral/Dextral Exaltation + Exalt ({}P / {}S open)", op, os),
                    detail: "Lock the side you need first (Sinistral = Prefix, Dextral = Suffix), or blind-Exalt once if low budget.".to_string(),
                    est_cost: "2-12 Ex".to_string(),
                });
                est_ex_cost += 8.0;
            } else {
                // Full 6 mods
                if high_t >= 3 && item.item_level >= 78 {
                    steps.push(CraftStep {
                        step_num: (steps.len() + 1) as u8,
                        action: "Annul/Whittle".to_string(),
                        title: "Full affixes: Omen of Whittling + Chaos Orb (replaces lowest-ilvl mod)".to_string(),
                        detail: "Only use Omen of Whittling when 4-5 mods are T1/T2 and one low-ilvl dead mod is holding the item back.".to_string(),
                        est_cost: "~1.5-3 Div".to_string(),
                    });
                    est_ex_cost += econ.ex_per_divine.max(100.0) * 1.5;
                } else {
                    steps.push(CraftStep {
                        step_num: (steps.len() + 1) as u8,
                        action: "Recombinate".to_string(),
                        title: "Full 6 mods: Recombinate T1 mod onto a fresh base or Stop & Sell".to_string(),
                        detail: "Do not spend Omens on a mid-tier 6-mod item. Recombinate if it has 1-2 T1 anchors, otherwise sell as-is.".to_string(),
                        est_cost: "0-5 Ex".to_string(),
                    });
                }
            }

            if !item.desecrated && op + os == 1 && item.item_level >= 75 {
                steps.push(CraftStep {
                    step_num: (steps.len() + 1) as u8,
                    action: "Desecrate".to_string(),
                    title: "Alternative final slot: Desecrate at Well of Souls (3-choice unveil)".to_string(),
                    detail: "Desecrating the last open affix gives 3 unveiled options instead of 1 random Exalt roll (use Omen of Abyssal Echoes for reroll on endgame gear).".to_string(),
                    est_cost: "8-25 Ex".to_string(),
                });
            }
        }
    }

    let ex_per_div = econ.ex_per_divine.max(100.0);
    let est_craft_cost_label = if est_ex_cost <= 0.0 {
        "0 Ex".to_string()
    } else if est_ex_cost >= ex_per_div * 0.7 {
        format!("~{:.1} Div ({:.0} Ex)", est_ex_cost / ex_per_div, est_ex_cost)
    } else {
        format!("~{:.0} Ex", est_ex_cost)
    };

    let (craft_verdict, buy_vs_craft_verdict) = if !craftable {
        (
            "UNCRAFTABLE".to_string(),
            "Item cannot be modified further. Compare directly on Trade2.".to_string(),
        )
    } else if incomplete {
        ("CHECK_ITEM".to_string(), "Verify the item before spending currency.".to_string())
    } else if item.item_level < 72 {
        (
            "STOP_AND_BUY".to_string(),
            "Low ilvl base: apply cheap Quality/Runes only, then buy an ilvl 78-82 upgrade on Trade2.".to_string(),
        )
    } else if est_ex_cost <= 15.0 && (op > 0 || os > 0 || guaranteed_gain_summary.is_some()) {
        (
            "FINISH_CRAFT".to_string(),
            format!(
                "Craft wins ({}) - low finishing cost vs buying a completed 5-6 mod rare.",
                est_craft_cost_label
            ),
        )
    } else if meta.score_100 >= 70 && op == 0 && os == 0 {
        (
            "STOP_AND_SELL".to_string(),
            "Already strong full-affix meta rare. Sell as-is instead of risking expensive Omen rerolls.".to_string(),
        )
    } else {
        (
            "STOP_AND_BUY".to_string(),
            format!(
                "Check Trade2 first: expected craft spend ({}) may exceed buying a finished upgrade.",
                est_craft_cost_label
            ),
        )
    };

    CraftPlan {
        mode: "item".to_string(),
        title: if item.name.is_empty() {
            item.base_name.clone()
        } else {
            format!("{} ({})", item.name, item.base_name)
        },
        slot_label: l1
            .as_ref()
            .map(|a| a.matched_slot.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| item.item_class.clone()),
        category,
        base_recommendation: item.base_name.clone(),
        item_level: item.item_level,
        recommended_ilvl: rec_ilvl,
        ilvl_warning,
        craftable,
        craft_verdict,
        one_line_hint: build_one_line_craft_hint(&item, &l1_notes),
        max_per_side,
        prefixes,
        suffixes,
        guaranteed_gain_summary,
        guaranteed_dps_delta: g_dps,
        guaranteed_ehp_delta: g_ehp,
        steps,
        target_hit_odds,
        est_craft_cost_label,
        buy_vs_craft_verdict,
        compare_buy_url,
    }
}

fn recommend_base_for_slot(slot: &str, category: &str, profile: &CharacterProfile) -> &'static str {
    let is_es = profile.stats.energy_shield > profile.stats.life * 0.45;
    let is_ev = profile.stats.evasion > profile.stats.armour;
    match (slot, category) {
        ("Boots", _) if is_es => "Sandsworn Sandals / Velvet Slippers (high ES base)",
        ("Boots", _) if is_ev => "Lizardscale Boots / Secutor Greaves (EV or EV/ES)",
        ("Boots", _) => "Stone Greaves / Ironclad Greaves (Armour base)",
        ("Body Armour", _) if is_es => "Vile Robe / Expert Hexer's Robe (pure ES) or Waxed Jacket",
        ("Body Armour", _) if is_ev => "Sleek Jacket / Studded Vest (high Evasion)",
        ("Body Armour", _) => "Steel Plate / Vaal Cuirass (high Armour)",
        ("Helmet", _) if is_es => "Kamasan Tiara / Feathered Tiara (pure ES)",
        ("Helmet", _) if is_ev => "Hunter Hood / Swathed Cap (Evasion)",
        ("Helmet", _) => "Elite Greathelm / Knight Helm (Armour)",
        ("Gloves", _) if is_es => "Sirenscale Gloves / Sombre Gloves (ES)",
        ("Gloves", _) => "Intricate Gloves / Moulded Mitts",
        ("Ring 1" | "Ring 2" | "Ring 3", _) => "Amethyst Ring (Chaos Res) or Prismatic / Breach Ring",
        ("Amulet", _) => "Solar Amulet (Spirit implicit) or Stellar / Gold Amulet",
        ("Belt", _) => "Heavy Belt / Utility Belt / Fine Belt",
        (_, "weapon.bow") => "Dualstring Bow or Zealot Bow (highest base phys/proj)",
        (_, "weapon.crossbow") => "Dyad Crossbow or Bombard Crossbow",
        (_, "weapon.wand") => "Siphoning Wand or Attuned Wand (ilvl 81+ for +5 skills)",
        (_, "weapon.staff") => "Voltaic / Chiming / Gelid Staff (ilvl 81+ for +6/+7 skills)",
        (_, "weapon.sceptre") => "Rattling Sceptre or Omen Sceptre (high Spirit + Minions)",
        (_, "weapon.warstaff") => "Gothic Quarterstaff or Slicing Quarterstaff (high base crit)",
        (_, "armour.focus") => "Plumed Focus or Crystal Focus (ES + +2 Spell Skills)",
        (_, "armour.quiver") => "Primed Quiver or Visceral Quiver (Attack Speed / Crit)",
        _ => "Highest endgame base for your defense/weapon type",
    }
}

/// Build a from-scratch PoE2 Craft Guide for upgrading a Weakest Slot.
pub fn build_scratch_craft_plan_for_slot(
    pools: &CraftPoolsCatalog,
    econ: &EconomyCache,
    slot: &str,
    category: &str,
    profile: &CharacterProfile,
    guide: Option<&TargetGuide>,
    league: &str,
    mode: &str,
) -> CraftPlan {
    let pool = pools.categories.get(category).cloned().unwrap_or_default();
    let rec_ilvl = pool.recommended_ilvl;
    let base_rec = recommend_base_for_slot(slot, category, profile);

    let mut target_hit_odds = compute_pool_hit_odds(&pool, "prefix", rec_ilvl, &[], Some(profile));
    target_hit_odds.extend(compute_pool_hit_odds(&pool, "suffix", rec_ilvl, &[], Some(profile)));

    let first_p = target_hit_odds.iter().find(|r| r.side == "prefix");
    let first_s = target_hit_odds.iter().find(|r| r.side == "suffix");
    let ess_hint = first_p
        .and_then(|r| r.essence_hint.as_deref())
        .or_else(|| first_s.and_then(|r| r.essence_hint.as_deref()))
        .unwrap_or("Greater Essence matching your build's core stat");

    let steps = vec![
        CraftStep {
            step_num: 1,
            action: "Base".to_string(),
            title: format!("Acquire ilvl {}+ Normal/Magic base", rec_ilvl),
            detail: format!(
                "Target base: {}. ilvl {} unlocks T1 prefixes and suffixes on {}.",
                base_rec, rec_ilvl, category
            ),
            est_cost: "1-5 Ex".to_string(),
        },
        CraftStep {
            step_num: 2,
            action: "Essence".to_string(),
            title: format!("Transmute + Augment -> {}", ess_hint),
            detail: format!(
                "Roll 1 strong anchor mod on Magic (e.g. {}), then hit with Greater Essence to force your second guaranteed mod on Rare upgrade.",
                first_p.map(|r| r.target_text.as_str()).unwrap_or("T1 Life / ES / Phys %")
            ),
            est_cost: "10-25 Ex".to_string(),
        },
        CraftStep {
            step_num: 3,
            action: "Omen + Exalt".to_string(),
            title: "Use Omen of Sinistral / Dextral Exaltation + Exalt for mod #4-#5".to_string(),
            detail: format!(
                "Target your open side cleanly. Top Suffix target: {}.",
                first_s
                    .map(|r| format!("{} ({:.1}% any tier)", r.target_text, r.any_tier_hit_pct))
                    .unwrap_or_else(|| "T1 Resistance / Speed".to_string())
            ),
            est_cost: "10-30 Ex".to_string(),
        },
        CraftStep {
            step_num: 4,
            action: "Desecrate".to_string(),
            title: "Finish mod #6 at Well of Souls (Desecrate unveil)".to_string(),
            detail: "Gives 3 veiled choices for your final affix instead of a blind Exalt.".to_string(),
            est_cost: "10-20 Ex".to_string(),
        },
        CraftStep {
            step_num: 5,
            action: "Quality/Runes".to_string(),
            title: "Quality to 20% + Artificer's Orbs + Optimal Runes / Soul Cores".to_string(),
            detail: "Socket Iron Runes (weapon/defences) or Resistance Runes to cap resistances.".to_string(),
            est_cost: "5-15 Ex".to_string(),
        },
    ];

    let empty_metrics = SlotMetrics {
        mod_count: 4,
        life: 60,
        ele_res: 40,
        chaos_res: 0,
        ms: if slot == "Boots" { 25 } else { 0 },
        weapon_dps: 0,
        armour_es: 0,
        armour_ev: 0,
        armour_ar: 0,
        quality: 20,
        empty_sockets: 0,
        open_prefixes: None,
        open_suffixes: None,
    };
    let (buy_url, _) = build_slot_upgrade_buy_url(
        slot,
        "RARE",
        "",
        category,
        &empty_metrics,
        profile,
        guide,
        league,
        mode,
    );

    let est_ex = 55.0;
    let ex_per_div = econ.ex_per_divine.max(100.0);
    let est_cost = format!("~{:.0} Ex (~{:.2} Div)", est_ex, est_ex / ex_per_div);

    let prefixes = (1..=3)
        .map(|i| AffixSlotDisplay {
            index: i,
            side: "prefix".to_string(),
            status: "open".to_string(),
            affix_name: format!("Target P{}", i),
            line: target_hit_odds
                .iter()
                .filter(|r| r.side == "prefix")
                .nth((i - 1) as usize)
                .map(|r| r.target_text.clone())
                .unwrap_or_else(|| "Open Prefix".to_string()),
            tier: Some(1),
        })
        .collect();
    let suffixes = (1..=3)
        .map(|i| AffixSlotDisplay {
            index: i,
            side: "suffix".to_string(),
            status: "open".to_string(),
            affix_name: format!("Target S{}", i),
            line: target_hit_odds
                .iter()
                .filter(|r| r.side == "suffix")
                .nth((i - 1) as usize)
                .map(|r| r.target_text.clone())
                .unwrap_or_else(|| "Open Suffix".to_string()),
            tier: Some(1),
        })
        .collect();

    CraftPlan {
        mode: "scratch".to_string(),
        title: format!("Craft {} Upgrade from Scratch", slot),
        slot_label: slot.to_string(),
        category: category.to_string(),
        base_recommendation: base_rec.to_string(),
        item_level: rec_ilvl,
        recommended_ilvl: rec_ilvl,
        ilvl_warning: None,
        craftable: true,
        craft_verdict: "START_SCRATCH".to_string(),
        one_line_hint: format!("Start on ilvl {}+ {} with {}.", rec_ilvl, base_rec, ess_hint),
        max_per_side: 3,
        prefixes,
        suffixes,
        guaranteed_gain_summary: Some("20% Quality + max Rune sockets included in final step.".to_string()),
        guaranteed_dps_delta: 0.0,
        guaranteed_ehp_delta: 0.0,
        steps,
        target_hit_odds,
        est_craft_cost_label: est_cost.clone(),
        buy_vs_craft_verdict: format!(
            "Mid-tier 5-mod rare typically costs {} to craft. Click Compare on Trade2: if an upgrade is listed for < 40 Ex, Buy wins.",
            est_cost
        ),
        compare_buy_url: buy_url,
    }
}
