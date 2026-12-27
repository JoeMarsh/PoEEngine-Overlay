//! Layer 2: Saved Alts upgrade check and Target Build Guide matching.

use poe2_paste::{ItemRarity, ParsedItem, TemplateTable};

use crate::evaluator::{evaluate_active_character, infer_trade_category};
use crate::models::{AltAndGuideVerdict, AltMatch, CharacterProfile, GuideMatch, TargetGuide};

fn norm_name(s: &str) -> String {
    s.trim()
        .strip_prefix("Foulborn ")
        .unwrap_or(s.trim())
        .to_ascii_lowercase()
}

/// Evaluate a parsed item against all non-active saved characters (Alts) and all Target Guides.
pub fn evaluate_alts_and_guides(
    tbl: &TemplateTable,
    raw_text: &str,
    cand: &ParsedItem,
    active_build_id: Option<&str>,
    all_profiles: &[CharacterProfile],
    guides: &[TargetGuide],
    mode: &str,
) -> AltAndGuideVerdict {
    let mut alt_hits = Vec::new();

    for prof in all_profiles {
        if active_build_id == Some(prof.id.as_str()) {
            continue;
        }
        // Fast Layer 1 evaluation (no combat sim needed for background alt screening -> <0.05 ms/alt)
        let ev = evaluate_active_character(tbl, raw_text, cand, prof, mode, "off", false);
        if ev.composite_pct >= 1.5 && !ev.matched_slot.is_empty() {
            let has_high = ev.build_breakers.iter().any(|b| b.severity == "high");
            alt_hits.push(AltMatch {
                build_id: prof.id.clone(),
                build_name: prof.name.clone(),
                ascendancy: prof.ascendancy.clone(),
                matched_slot: ev.matched_slot,
                composite_pct: ev.composite_pct,
                dps_pct: ev.dps_pct,
                ehp_pct: ev.ehp_pct,
                has_high_breaker: has_high,
            });
        }
    }
    alt_hits.sort_by(|a, b| {
        b.composite_pct
            .partial_cmp(&a.composite_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    alt_hits.truncate(3);

    let mut guide_matches = Vec::new();
    let cand_cat = infer_trade_category("", cand).unwrap_or_default();
    let cand_name_norm = norm_name(if cand.name.is_empty() {
        &cand.base_name
    } else {
        &cand.name
    });

    for g in guides {
        // 1. Exact Unique match
        if matches!(cand.rarity, ItemRarity::Unique | ItemRarity::Relic) && !cand_name_norm.is_empty() {
            if let Some(slot_hit) = g
                .gear_slots
                .iter()
                .find(|s| s.rarity.eq_ignore_ascii_case("UNIQUE") && norm_name(&s.name) == cand_name_norm)
            {
                guide_matches.push(GuideMatch {
                    guide_id: g.id.clone(),
                    guide_name: g.name.clone(),
                    status: "unique_match".to_string(),
                    label: format!("Guide Unique ({})", slot_hit.slot),
                    detail: format!("Core unique for {}.", g.name),
                });
                continue;
            }
            if g.early_uniques
                .iter()
                .any(|u| norm_name(u) == cand_name_norm)
            {
                guide_matches.push(GuideMatch {
                    guide_id: g.id.clone(),
                    guide_name: g.name.clone(),
                    status: "unique_match".to_string(),
                    label: "Guide Leveling Unique".to_string(),
                    detail: format!("Recommended leveling unique for {}.", g.name),
                });
                continue;
            }
        }

        // 2. Weapon / offhand alignment
        let is_weapon_or_offhand = cand_cat.starts_with("weapon.")
            || matches!(
                cand_cat.as_str(),
                "armour.shield" | "armour.buckler" | "armour.quiver" | "armour.focus"
            );
        if is_weapon_or_offhand {
            let allowed: Vec<&str> = g
                .gear_slots
                .iter()
                .filter(|s| s.slot == "Weapon 1" || s.slot == "Weapon 2")
                .map(|s| s.category.as_str())
                .filter(|c| !c.is_empty())
                .collect();
            if !allowed.is_empty() {
                if allowed.contains(&cand_cat.as_str()) {
                    guide_matches.push(GuideMatch {
                        guide_id: g.id.clone(),
                        guide_name: g.name.clone(),
                        status: "fit".to_string(),
                        label: format!("Fits Guide Weapon ({})", g.name),
                        detail: format!("Matches target weapon/offhand category {}.", cand_cat),
                    });
                }
                continue;
            }
        }

        // 3. Defense + offense stat profile alignment for armour/jewellery
        let has_life = cand
            .mods
            .iter()
            .any(|m| tbl.stat_name(m.stat_id) == "Life" && m.value >= 40.0);
        let has_es = cand
            .armour_data
            .as_ref()
            .map(|a| a.energy_shield >= 60.0)
            .unwrap_or(false)
            || cand
                .mods
                .iter()
                .any(|m| tbl.stat_name(m.stat_id) == "EnergyShield" && m.value >= 25.0);
        let has_res = cand
            .mods
            .iter()
            .any(|m| tbl.stat_name(m.stat_id).contains("Resist") && m.value >= 20.0);
        let has_spell = cand.matched_lines.iter().any(|l| {
            let k = &l.normalized_key;
            k.contains("spell") || k.contains("cast speed") || k.contains("level of all spell")
        });
        let has_atk = cand.matched_lines.iter().any(|l| {
            let k = &l.normalized_key;
            k.contains("to attacks") || k.contains("attack speed") || k.contains("physical damage")
        });

        let def_ok = if g.is_es_heavy { has_es } else { has_life };
        let off_ok = if g.is_spell { has_spell } else { has_atk };
        if (def_ok && has_res) || (def_ok && off_ok) {
            guide_matches.push(GuideMatch {
                guide_id: g.id.clone(),
                guide_name: g.name.clone(),
                status: "fit".to_string(),
                label: format!("Fits Guide ({})", g.name),
                detail: format!(
                    "Matches {} profile ({} / {}).",
                    g.name,
                    if g.is_es_heavy { "ES" } else { "Life" },
                    if g.is_spell { "Spell" } else { "Attack" }
                ),
            });
        }
    }
    guide_matches.truncate(3);

    AltAndGuideVerdict {
        best_alt_upgrades: alt_hits,
        guide_matches,
    }
}
