//! Hub Drawer Tab 1: Weakest Slots upgrade headroom ranker & pre-filled Trade2 Buy URL builder.
//! Mirrors `PoEEngine-Trade`'s `rankSlotsForUpgrade` and `buildUpgradeSearchUrl` so clicking
//! "Buy" opens Chrome straight into Trade2 with Trade Copilot ready to score listings.

use poe2_moddb::ModType;
use poe2_paste::{parse_clipboard_item, ItemRarity, ModLineSource, ParsedItem, TemplateTable};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::evaluator::infer_trade_category;
use crate::models::{CharacterProfile, TargetGuide};
use crate::price_check::{encode_trade2_query_slug, TRADE2_SEARCH_BASE_URL};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotMetrics {
    pub mod_count: usize,
    pub life: i32,
    pub ele_res: i32,
    pub chaos_res: i32,
    pub ms: i32,
    pub weapon_dps: i32,
    pub armour_es: i32,
    pub armour_ev: i32,
    pub armour_ar: i32,
    pub quality: i32,
    pub empty_sockets: usize,
    pub open_prefixes: Option<u8>,
    pub open_suffixes: Option<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeakestSlotEntry {
    pub slot: String,
    #[serde(default)]
    pub display_slot: String,
    #[serde(default)]
    pub is_swap: bool,
    pub name: String,
    pub base: String,
    pub rarity: String,
    pub category: String,
    pub headroom: u8,
    pub reason: String,
    pub guide_hint: String,
    pub buy_url: String,
    pub buy_summary: String,
    pub raw_item: String,
    pub metrics: SlotMetrics,
}

fn sum_base_stats(tbl: &TemplateTable, parsed: &ParsedItem, names: &[&str]) -> f64 {
    parsed
        .mods
        .iter()
        .filter(|m| m.kind() == ModType::Base && names.contains(&tbl.stat_name(m.stat_id)))
        .map(|m| m.value)
        .sum()
}

fn find_move_speed(tbl: &TemplateTable, parsed: &ParsedItem) -> f64 {
    parsed
        .mods
        .iter()
        .filter(|m| tbl.stat_name(m.stat_id) == "MovementSpeed")
        .map(|m| m.value)
        .sum()
}

fn encode_league(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Build a pre-filled native PoE2 `/trade2` B64Gzip weighted-sum upgrade URL for an equipped slot.
pub fn build_slot_upgrade_buy_url(
    slot: &str,
    rarity: &str,
    item_name: &str,
    category: &str,
    metrics: &SlotMetrics,
    profile: &CharacterProfile,
    guide: Option<&TargetGuide>,
    league: &str,
    mode: &str,
) -> (String, String) {
    let clean_league = if league.trim().is_empty() {
        "Standard"
    } else {
        league.trim()
    };
    let char_lvl = profile.level;
    let max_level = if char_lvl > 0 && char_lvl < 90 {
        char_lvl
    } else {
        0
    };
    let is_early = max_level > 0 && max_level <= 35;
    let is_leveling = max_level > 0 && max_level <= 75;

    let is_attack = guide
        .map(|g| g.is_attack)
        .unwrap_or(profile.stats.is_attack != 0);
    let is_es_heavy = guide
        .map(|g| g.is_es_heavy)
        .unwrap_or(profile.stats.energy_shield > profile.stats.life * 0.45);
    let is_crit = profile.stats.crit_chance >= 25.0;
    let needs_chaos = !is_early && profile.resistances.chaos < 60.0;

    let guide_slot = guide.and_then(|g| g.gear_slots.iter().find(|gs| gs.slot == slot));
    let target_unique = if let Some(gs) = guide_slot {
        if gs.rarity.eq_ignore_ascii_case("UNIQUE") && !gs.name.is_empty() {
            Some(gs.name.as_str())
        } else {
            None
        }
    } else if rarity.eq_ignore_ascii_case("UNIQUE") && !item_name.is_empty() {
        Some(item_name)
    } else {
        None
    };

    if let Some(uname) = target_unique {
        let clean_name = uname.trim().strip_prefix("Foulborn ").unwrap_or(uname.trim());
        let mut filters = serde_json::Map::new();
        if max_level > 0 {
            filters.insert(
                "req_filters".to_string(),
                json!({ "disabled": false, "filters": { "lvl": { "max": max_level } } }),
            );
        }
        let query = json!({
            "status": { "option": "available" },
            "name": clean_name,
            "filters": Value::Object(filters),
            "stats": [{ "type": "and", "filters": [] }]
        });
        let slug = encode_trade2_query_slug(&query).unwrap_or_default();
        let url = format!("{}/{}/{}", TRADE2_SEARCH_BASE_URL, encode_league(clean_league), slug);
        let summary = if max_level > 0 {
            format!("Unique: {} (<= Lv {})", clean_name, max_level)
        } else {
            format!("Unique: {}", clean_name)
        };
        return (url, summary);
    }

    let eff_cat = guide_slot
        .filter(|gs| {
            !gs.category.is_empty()
                && matches!(
                    slot,
                    "Weapon 1" | "Weapon 2" | "Weapon 1 Swap" | "Weapon 2 Swap"
                )
        })
        .map(|gs| gs.category.as_str())
        .unwrap_or(category);

    let mut filters = serde_json::Map::new();
    filters.insert(
        "type_filters".to_string(),
        json!({
            "filters": {
                "category": { "option": eff_cat },
                "rarity": { "option": "nonunique" }
            }
        }),
    );
    if max_level > 0 {
        filters.insert(
            "req_filters".to_string(),
            json!({ "disabled": false, "filters": { "lvl": { "max": max_level } } }),
        );
    }

    let mut and_filters: Vec<Value> = Vec::new();
    let mut weight_filters: Vec<Value> = Vec::new();
    let mut equip_filters = serde_json::Map::new();
    let mut summary_parts = vec![slot.to_string()];
    if max_level > 0 {
        summary_parts.push(format!("<= Lv {}", max_level));
    }

    let (ehp_boost, dps_boost): (f64, f64) = match mode {
        "hc" => (1.6, 0.6),
        "dps" => (0.7, 1.5),
        _ => (1.0, 1.0),
    };

    if eff_cat == "armour.boots" {
        let cap = if max_level > 0 && max_level <= 20 {
            10
        } else if is_early {
            15
        } else if max_level > 0 && max_level <= 55 {
            20
        } else {
            25
        };
        let ms_floor = cap.max(metrics.ms).min(35);
        if ms_floor >= 10 {
            and_filters.push(json!({ "id": "explicit.stat_2250533757", "value": { "min": ms_floor } }));
            summary_parts.push(format!("{}%+ MS", ms_floor));
        }
    }

    if eff_cat.starts_with("weapon.") {
        if is_attack && !matches!(eff_cat, "weapon.wand" | "weapon.staff" | "weapon.sceptre") {
            if metrics.weapon_dps > 20 && eff_cat == category {
                let floor = ((metrics.weapon_dps as f64) * if is_early { 1.1 } else { 1.05 }).round() as i32;
                equip_filters.insert("dps".to_string(), json!({ "min": floor }));
                summary_parts.push(format!(">={} DPS", floor));
            }
            weight_filters.push(json!({ "id": "explicit.stat_1509134228", "value": { "weight": 1.5 } }));
            weight_filters.push(json!({ "id": "explicit.stat_681332047", "value": { "weight": 2.0 } }));
        } else {
            weight_filters.push(json!({ "id": "explicit.stat_124131830", "value": { "weight": 35 } }));
            weight_filters.push(json!({ "id": "explicit.stat_2974417149", "value": { "weight": 1.0 } }));
            weight_filters.push(json!({ "id": "explicit.stat_2891184298", "value": { "weight": 2.5 } }));
            weight_filters.push(json!({ "id": "explicit.stat_789117908", "value": { "weight": 0.6 } }));
            summary_parts.push("Weighted Caster".to_string());
        }
    } else {
        if !is_es_heavy {
            weight_filters.push(json!({ "id": "pseudo.pseudo_total_life", "value": { "weight": (1.2 * ehp_boost * 100.0).round() / 100.0 } }));
        } else {
            weight_filters.push(json!({ "id": "pseudo.pseudo_total_energy_shield", "value": { "weight": (1.1 * ehp_boost * 100.0).round() / 100.0 } }));
            if !is_early && matches!(slot, "Helmet" | "Body Armour" | "Gloves" | "Boots") && metrics.armour_es >= 80 {
                let es_floor = ((metrics.armour_es as f64) * 0.95).round() as i32;
                equip_filters.insert("es".to_string(), json!({ "min": es_floor }));
                summary_parts.push(format!(">={} ES", es_floor));
            }
        }
        if !is_early && metrics.ele_res >= 35 {
            let res_floor = (((metrics.ele_res as f64) * if is_leveling { 0.55 } else { 0.65 }).round() as i32).max(20);
            and_filters.push(json!({ "id": "pseudo.pseudo_total_elemental_resistance", "value": { "min": res_floor } }));
            summary_parts.push(format!("{}%+ Ele Res", res_floor));
        }
        weight_filters.push(json!({ "id": "pseudo.pseudo_total_elemental_resistance", "value": { "weight": ehp_boost } }));
        if needs_chaos {
            weight_filters.push(json!({ "id": "pseudo.pseudo_total_chaos_resistance", "value": { "weight": (1.6 * ehp_boost * 100.0).round() / 100.0 } }));
        }
        weight_filters.push(json!({ "id": "pseudo.pseudo_total_attributes", "value": { "weight": 0.45 } }));

        if matches!(eff_cat, "accessory.ring" | "armour.gloves") {
            if is_attack {
                weight_filters.push(json!({ "id": "explicit.stat_3032590688", "value": { "weight": (2.8 * dps_boost * 100.0).round() / 100.0 } }));
                weight_filters.push(json!({ "id": "explicit.stat_681332047", "value": { "weight": (3.5 * dps_boost * 100.0).round() / 100.0 } }));
            } else {
                weight_filters.push(json!({ "id": "explicit.stat_2891184298", "value": { "weight": (3.5 * dps_boost * 100.0).round() / 100.0 } }));
            }
            if is_crit {
                weight_filters.push(json!({ "id": "explicit.stat_3556824919", "value": { "weight": (1.8 * dps_boost * 100.0).round() / 100.0 } }));
            }
        } else if eff_cat == "accessory.amulet" {
            weight_filters.push(json!({ "id": "explicit.stat_4283407333", "value": { "weight": (45.0 * dps_boost).round() } }));
            weight_filters.push(json!({ "id": "explicit.stat_2704225257", "value": { "weight": 1.5 } }));
        }
    }

    if !equip_filters.is_empty() {
        filters.insert(
            "equipment_filters".to_string(),
            json!({ "disabled": false, "filters": Value::Object(equip_filters) }),
        );
    }

    let mut stat_groups = vec![json!({ "type": "and", "filters": and_filters })];
    if !weight_filters.is_empty() {
        stat_groups.push(json!({ "type": "weight", "value": { "min": 1 }, "filters": weight_filters }));
    }

    let query = json!({
        "status": { "option": "available" },
        "filters": Value::Object(filters),
        "stats": stat_groups
    });
    let slug = encode_trade2_query_slug(&query).unwrap_or_default();
    let url = format!("{}/{}/{}", TRADE2_SEARCH_BASE_URL, encode_league(clean_league), slug);
    (url, summary_parts.join(" | "))
}

/// Rank all tradeable equipped slots on `profile` from weakest to strongest upgrade priority.
pub fn rank_weakest_slots(
    tbl: &TemplateTable,
    profile: &CharacterProfile,
    guide: Option<&TargetGuide>,
    league: &str,
    mode: &str,
) -> Vec<WeakestSlotEntry> {
    let is_es_heavy = profile.stats.energy_shield > profile.stats.life * 0.45;
    let is_attack = profile.stats.is_attack != 0;
    let mut ranked = Vec::new();

    for eq in &profile.equipped_slots {
        if eq.slot.contains("Flask") || eq.slot.contains("Charm") {
            continue;
        }
        let is_swap_slot = eq.slot.contains("Swap");
        if eq.raw.trim().is_empty() {
            continue;
        }
        let parsed = parse_clipboard_item(tbl, &eq.raw);
        let Some(category) = infer_trade_category(&eq.slot, &parsed) else {
            continue;
        };
        if category == "jewel" {
            continue;
        }
        let display_slot = match eq.slot.as_str() {
            "Weapon 1 Swap" => "Set II Weapon".to_string(),
            "Weapon 2 Swap" => {
                if category.starts_with("weapon.") {
                    "Set II Weapon 2".to_string()
                } else {
                    "Set II Offhand".to_string()
                }
            }
            other => other.to_string(),
        };

        let is_unique = matches!(parsed.rarity, ItemRarity::Unique | ItemRarity::Relic);
        let mod_count = parsed
            .matched_lines
            .iter()
            .filter(|l| {
                matches!(
                    l.source,
                    ModLineSource::Explicit
                        | ModLineSource::Fractured
                        | ModLineSource::Desecrated
                        | ModLineSource::Crafted
                )
            })
            .count();
        let life = sum_base_stats(tbl, &parsed, &["Life"]).round() as i32;
        let ele_res = (sum_base_stats(tbl, &parsed, &["FireResist", "ColdResist", "LightningResist"])
            + sum_base_stats(tbl, &parsed, &["ElementalResist"]) * 3.0)
            .round() as i32;
        let chaos_res = sum_base_stats(tbl, &parsed, &["ChaosResist"]).round() as i32;
        let ms = find_move_speed(tbl, &parsed).round() as i32;
        let weapon_dps = parsed
            .weapon_data
            .as_ref()
            .map(|w| w.total_dps.round() as i32)
            .unwrap_or(0);
        let armour_es = parsed
            .armour_data
            .as_ref()
            .map(|a| a.energy_shield.round() as i32)
            .unwrap_or(0);
        let armour_ev = parsed
            .armour_data
            .as_ref()
            .map(|a| a.evasion.round() as i32)
            .unwrap_or(0);
        let armour_ar = parsed
            .armour_data
            .as_ref()
            .map(|a| a.armour.round() as i32)
            .unwrap_or(0);
        let filled_runes = parsed
            .matched_lines
            .iter()
            .filter(|m| m.source == ModLineSource::Rune)
            .count()
            .max(parsed.runes.len());
        let empty_sockets = (parsed.socket_count as usize).saturating_sub(filled_runes);

        let mut headroom: i32 = 30;
        let mut reasons: Vec<String> = Vec::new();

        if is_unique {
            headroom = 18;
            reasons.push("Unique slot (check higher roll / corruption)".to_string());
        } else {
            if mod_count <= 3 {
                headroom += 28;
                reasons.push(format!("Only {} explicit mods", mod_count));
            } else if mod_count == 4 {
                headroom += 15;
                reasons.push("4 explicit mods (room for 5-6 mod upgrade)".to_string());
            }

            if eq.slot == "Boots" {
                if ms < 25 {
                    headroom += 30;
                    reasons.push(format!("Low Movement Speed ({}%)", ms));
                } else if ms < 30 {
                    headroom += 14;
                    reasons.push(format!("{}% MS (30-35% MS available)", ms));
                }
            }

            if eq.slot == "Weapon 1" || eq.slot == "Weapon 1 Swap" {
                if is_attack && weapon_dps > 0 && weapon_dps < 550 {
                    headroom += 26;
                    reasons.push(format!("{} Weapon DPS (large DPS headroom)", weapon_dps));
                } else if is_attack && weapon_dps > 0 && weapon_dps < 750 {
                    headroom += 14;
                    reasons.push(format!("{} Weapon DPS", weapon_dps));
                } else if !is_attack {
                    let has_lvl = parsed
                        .matched_lines
                        .iter()
                        .any(|l| l.normalized_key.contains("level of all") && l.normalized_key.contains("skills"));
                    if !has_lvl {
                        headroom += 28;
                        reasons.push("No +Skill Levels on caster weapon".to_string());
                    }
                }
            } else if matches!(
                eq.slot.as_str(),
                "Ring 1" | "Ring 2" | "Ring 3" | "Belt" | "Amulet" | "Helmet" | "Gloves" | "Boots" | "Body Armour"
            ) {
                if !is_es_heavy && life < 65 && eq.slot != "Amulet" {
                    headroom += 18;
                    reasons.push(if life > 0 {
                        format!("Low Life (+{})", life)
                    } else {
                        "Missing Life roll".to_string()
                    });
                }
                if is_es_heavy
                    && matches!(eq.slot.as_str(), "Helmet" | "Body Armour" | "Gloves" | "Boots")
                    && armour_es < 200
                {
                    headroom += 20;
                    reasons.push(format!("Low ES ({})", armour_es));
                }
                if matches!(
                    eq.slot.as_str(),
                    "Ring 1" | "Ring 2" | "Ring 3" | "Belt" | "Boots" | "Gloves" | "Helmet"
                ) && ele_res < 45
                {
                    headroom += 14;
                    reasons.push(format!("Low Ele Res ({}%)", ele_res));
                }
            }

            if parsed.quality < 15 && (parsed.weapon_data.is_some() || parsed.armour_data.is_some()) {
                headroom += 6;
                reasons.push(format!("Quality {}% (easy +20%)", parsed.quality));
            }
            if empty_sockets > 0 {
                headroom += 8;
                reasons.push(format!("{} empty rune socket(s)", empty_sockets));
            }
            if chaos_res == 0
                && profile.resistances.chaos < 50.0
                && matches!(eq.slot.as_str(), "Ring 1" | "Ring 2" | "Belt" | "Amulet")
            {
                headroom += 8;
                reasons.push("Open room for Chaos Res".to_string());
            }
        }

        if reasons.is_empty() {
            if weapon_dps > 0 {
                reasons.push(format!("{} DPS | {} mods", weapon_dps, mod_count));
            } else {
                reasons.push(format!("+{} Life | {}% Ele Res | {} mods", life, ele_res, mod_count));
            }
        }

        let metrics = SlotMetrics {
            mod_count,
            life,
            ele_res,
            chaos_res,
            ms,
            weapon_dps,
            armour_es,
            armour_ev,
            armour_ar,
            quality: parsed.quality,
            empty_sockets,
            open_prefixes: parsed.open_prefixes,
            open_suffixes: parsed.open_suffixes,
        };

        let guide_hint = guide
            .and_then(|g| g.gear_slots.iter().find(|gs| gs.slot == eq.slot))
            .map(|gs| {
                if gs.rarity.eq_ignore_ascii_case("UNIQUE") {
                    format!("Guide Unique: {}", gs.name)
                } else {
                    format!("Guide target: {}", gs.base)
                }
            })
            .unwrap_or_default();

        let (buy_url, buy_summary) = build_slot_upgrade_buy_url(
            &eq.slot,
            parsed.rarity.as_str(),
            &eq.name,
            &category,
            &metrics,
            profile,
            guide,
            league,
            mode,
        );

        // Keep Set I / core armour slightly ahead of secondary Set II swaps on close ties
        if is_swap_slot {
            headroom -= 8;
        }

        ranked.push(WeakestSlotEntry {
            slot: eq.slot.clone(),
            display_slot,
            is_swap: is_swap_slot,
            name: eq.name.clone(),
            base: eq.base.clone(),
            rarity: parsed.rarity.as_str().to_string(),
            category,
            headroom: headroom.clamp(10, 99) as u8,
            reason: reasons.into_iter().take(2).collect::<Vec<_>>().join(" | "),
            guide_hint,
            buy_url,
            buy_summary,
            raw_item: eq.raw.clone(),
            metrics,
        });
    }

    ranked.sort_by(|a, b| b.headroom.cmp(&a.headroom));
    ranked
}
