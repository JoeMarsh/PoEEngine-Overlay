//! Layer 3: Offline Known Meta Build + Stat-Weight Scoring.
//! Uses the compact `data/meta_builds.json` archetype stat-weight catalog exported from
//! public `poeengine.com` builds so off-build meta rares and valuable uniques are never vendored.

use std::collections::BTreeMap;

use poe2_moddb::ModType;
use poe2_paste::{ItemRarity, ParsedItem, TemplateTable};

use crate::evaluator::infer_trade_category;
use crate::models::{MetaBuildHit, MetaCatalog, MetaValueVerdict};

/// Load embedded `data/meta_builds.json` catalog.
pub fn load_embedded_meta_catalog() -> MetaCatalog {
    const RAW: &str = include_str!("../../data/meta_builds.json");
    serde_json::from_str(RAW).unwrap_or_default()
}

/// Extract normalized `stat_key -> strength (0.0..=1.5)` features from a parsed PoE2 item
/// using local weapon/armour numbers, global mods, and `Ctrl+Alt+C` tier/roll data.
fn extract_item_meta_features(
    tbl: &TemplateTable,
    item: &ParsedItem,
) -> (BTreeMap<String, f64>, u8) {
    let mut feats: BTreeMap<String, f64> = BTreeMap::new();
    let mut add = |k: &str, v: f64| {
        if v <= 0.0 {
            return;
        }
        let e = feats.entry(k.to_string()).or_insert(0.0);
        *e = (*e + v).min(1.8);
    };

    // Local weapon DPS, attack speed, elemental damage, and local crit strength
    if let Some(ref wd) = item.weapon_data {
        if wd.total_dps >= 180.0 {
            let norm = (wd.total_dps / 380.0).clamp(0.35, 1.65);
            add("weapon_dps", norm);
        }
        if wd.phys_dps >= 160.0 {
            add("phys_damage", (wd.phys_dps / 320.0).clamp(0.3, 1.45));
        }
        if wd.ele_dps >= 120.0 {
            let e_norm = (wd.ele_dps / 320.0).clamp(0.25, 1.35);
            if wd.light_max > 0.0 {
                add("lightning_damage", e_norm);
            }
            if wd.cold_max > 0.0 {
                add("cold_damage", e_norm);
            }
            if wd.fire_max > 0.0 {
                add("fire_damage", e_norm);
            }
        }
        if wd.attack_speed_inc >= 12.0 {
            add("attack_speed", (wd.attack_speed_inc / 22.0).clamp(0.3, 1.45));
        }
        if wd.crit_chance >= 7.5 {
            add("crit_chance", ((wd.crit_chance - 5.0) / 5.0).clamp(0.3, 1.4));
        }
    }

    // Local armour defence strength
    if let Some(ref ad) = item.armour_data {
        if ad.energy_shield >= 120.0 {
            add("es", (ad.energy_shield / 450.0).clamp(0.25, 1.5));
        }
        if ad.evasion >= 350.0 {
            add("evasion", (ad.evasion / 1300.0).clamp(0.25, 1.4));
        }
        if ad.armour >= 400.0 {
            add("armour", (ad.armour / 1500.0).clamp(0.25, 1.4));
        }
    }

    if let Some(sp) = item.spirit {
        if sp >= 30 {
            add("spirit", (sp as f64 / 60.0).clamp(0.3, 1.5));
        }
    }

    // Count high-tier (T1/T2) explicit/fractured/desecrated affixes from Ctrl+Alt+C
    let mut high_tier_count: u8 = 0;
    let mut seen_high_groups = Vec::new();
    for ml in &item.matched_lines {
        if let Some(t) = ml.tier {
            if t <= 2 && ml.affix_slot.is_some() {
                let gid = ml.affix_group_id.unwrap_or(u16::MAX);
                if gid == u16::MAX || !seen_high_groups.contains(&gid) {
                    if gid != u16::MAX {
                        seen_high_groups.push(gid);
                    }
                    high_tier_count = high_tier_count.saturating_add(1);
                }
            }
        }
    }

    // Map global mods to meta stat keys
    let mut ele_res_sum = 0.0;
    let mut attr_sum = 0.0;
    for m in &item.mods {
        let sname = tbl.stat_name(m.stat_id);
        let v = m.value;
        if v <= 0.0 {
            continue;
        }
        match (sname, m.kind()) {
            ("Life", ModType::Base) => add("life", (v / 95.0).clamp(0.15, 1.35)),
            ("EnergyShield", ModType::Base) => add("es", (v / 65.0).clamp(0.15, 1.3)),
            ("EnergyShield", ModType::Inc) => add("es", (v / 35.0).clamp(0.15, 1.2)),
            ("FireResist" | "ColdResist" | "LightningResist", ModType::Base) => ele_res_sum += v,
            ("ElementalResist", ModType::Base) => ele_res_sum += v * 3.0,
            ("ChaosResist", ModType::Base) => add("chaos_res", (v / 28.0).clamp(0.2, 1.4)),
            ("Str" | "Dex" | "Int", ModType::Base) => attr_sum += v,
            ("AllAttributes", ModType::Base) => attr_sum += v * 3.0,
            ("MovementSpeed", ModType::Inc | ModType::Base) => {
                add("move_speed", (v / 28.0).clamp(0.2, 1.5))
            }
            ("Spirit", ModType::Base) => add("spirit", (v / 45.0).clamp(0.25, 1.5)),
            ("Mana", ModType::Base) => add("mana", (v / 110.0).clamp(0.15, 1.2)),
            ("ManaRegen" | "ManaRecoveryRate" | "ManaRegenRecovery", ModType::Inc) => {
                add("mana_regen", (v / 45.0).clamp(0.15, 1.2))
            }
            ("CritChance", ModType::Inc) => add("crit_chance", (v / 35.0).clamp(0.2, 1.3)),
            ("CritMultiplier", ModType::Base) => add("crit_damage", (v / 30.0).clamp(0.2, 1.4)),
            ("SpellDamage", ModType::Inc) => add("spell_damage", (v / 60.0).clamp(0.2, 1.4)),
            ("LightningDamage", ModType::Inc) => {
                add("lightning_damage", (v / 55.0).clamp(0.2, 1.3))
            }
            ("ColdDamage", ModType::Inc) => add("cold_damage", (v / 55.0).clamp(0.2, 1.3)),
            ("FireDamage", ModType::Inc) => add("fire_damage", (v / 55.0).clamp(0.2, 1.3)),
            ("ChaosDamage", ModType::Inc) => add("chaos_damage", (v / 55.0).clamp(0.2, 1.3)),
            ("Speed", ModType::Inc) => {
                if (m.flags & 2) != 0 || (m.flags & 16) != 0 {
                    add("cast_speed", (v / 22.0).clamp(0.2, 1.4));
                } else {
                    add("attack_speed", (v / 20.0).clamp(0.2, 1.4));
                }
            }
            (
                "PhysicalMin" | "PhysicalMax" | "FireMin" | "FireMax" | "ColdMin" | "ColdMax"
                | "LightningMin" | "LightningMax",
                ModType::Base,
            ) => add("flat_attack_damage", (v / 32.0).clamp(0.15, 1.2)),
            _ => {}
        }
    }

    if ele_res_sum >= 25.0 {
        add("ele_res", (ele_res_sum / 85.0).clamp(0.25, 1.5));
    }
    if attr_sum >= 25.0 {
        add("all_attrs", (attr_sum / 65.0).clamp(0.2, 1.2));
    }

    // Skill-level and minion/caster mod lines directly from normalized keys
    for ml in &item.matched_lines {
        let k = &ml.normalized_key;
        if k.contains("level of all spell")
            || k.contains("level of all lightning spell")
            || k.contains("level of all cold spell")
            || k.contains("level of all fire spell")
            || k.contains("level of all chaos spell")
        {
            let lvl = ml.roll_ranges.first().map(|r| r.value).unwrap_or(2.0);
            add("lvl_spell", (lvl / 3.0).clamp(0.6, 1.7));
        } else if k.contains("level of all minion") {
            add("lvl_minion", 1.35);
        } else if k.contains("level of all projectile") {
            add("lvl_projectile", 1.35);
        } else if k.contains("level of all melee") {
            add("lvl_melee", 1.35);
        } else if k.contains("level of all") && k.contains("skills") {
            add("lvl_spell", 1.3);
            add("lvl_projectile", 1.25);
            add("lvl_melee", 1.25);
            add("lvl_minion", 1.25);
        } else if k.contains("minions deal") {
            add("minion_damage", 0.95);
        }
    }

    (feats, high_tier_count)
}

/// Score an item offline against the Known Meta Build catalog in <0.1 ms.
pub fn score_meta_value(
    tbl: &TemplateTable,
    item: &ParsedItem,
    catalog: &MetaCatalog,
) -> MetaValueVerdict {
    // 1. Check Meta Uniques first
    if matches!(item.rarity, ItemRarity::Unique | ItemRarity::Relic) {
        let cname = item
            .name
            .trim()
            .strip_prefix("Foulborn ")
            .unwrap_or(item.name.trim())
            .to_ascii_lowercase();
        if let Some(mu) = catalog
            .meta_uniques
            .iter()
            .find(|u| u.name.to_ascii_lowercase() == cname)
        {
            let score: u8 = if mu.est_divines >= 10.0 {
                96
            } else if mu.est_divines >= 2.0 {
                86
            } else if mu.est_divines >= 0.5 {
                74
            } else {
                66
            };
            let top_builds = mu
                .builds
                .iter()
                .take(3)
                .map(|bn| MetaBuildHit {
                    build_id: bn.to_ascii_lowercase().replace(' ', "_"),
                    build_name: bn.clone(),
                    defense_profile: "unique".to_string(),
                    score_100: score,
                    matched_stats: vec![format!("Core Unique ({})", mu.slot)],
                })
                .collect();
            return MetaValueVerdict {
                score_100: score,
                do_not_vendor: true,
                tier_label: if score >= 85 {
                    "Jackpot Unique"
                } else {
                    "Meta Unique"
                }
                .to_string(),
                summary: format!(
                    "Used by {} (~{:.1} Div ref) - Do Not Vendor",
                    mu.builds.first().map(|s| s.as_str()).unwrap_or("meta builds"),
                    mu.est_divines
                ),
                top_builds,
                matched_meta_unique: Some(mu.name.clone()),
                top_trade_stat_keys: Vec::new(),
                high_tier_mod_count: 0,
            };
        }
    }

    let (feats, high_tier_count) = extract_item_meta_features(tbl, item);
    let cand_cat = infer_trade_category("", item).unwrap_or_default();
    let is_weapon_or_offhand = cand_cat.starts_with("weapon.")
        || matches!(
            cand_cat.as_str(),
            "armour.shield" | "armour.buckler" | "armour.quiver" | "armour.focus"
        );

    // Tier & roll quality bonus when Ctrl+Alt+C advanced metadata is available
    let mut tier_bonus = 0.0f64;
    if high_tier_count >= 4 {
        tier_bonus += 22.0;
    } else if high_tier_count == 3 {
        tier_bonus += 15.0;
    } else if high_tier_count == 2 {
        tier_bonus += 9.0;
    } else if high_tier_count == 1 {
        tier_bonus += 4.0;
    }

    // Open affix crafting bonus on high-ilvl non-corrupted rares with T1/T2 mods
    let open_total = item.open_prefixes.unwrap_or(0) + item.open_suffixes.unwrap_or(0);
    if !item.corrupted && !item.mirrored && open_total > 0 && high_tier_count >= 2 && item.item_level >= 75 {
        tier_bonus += 7.0;
    }

    // Average roll % across lines with roll ranges
    let mut roll_sum = 0.0;
    let mut roll_n = 0usize;
    for ml in &item.matched_lines {
        for rr in &ml.roll_ranges {
            roll_sum += rr.roll_pct().clamp(0.0, 100.0);
            roll_n += 1;
        }
    }
    if roll_n > 0 {
        let avg_roll = roll_sum / (roll_n as f64);
        if avg_roll >= 75.0 {
            tier_bonus += 6.0;
        } else if avg_roll >= 55.0 {
            tier_bonus += 3.0;
        }
    }

    let mut hits: Vec<(f64, MetaBuildHit, Vec<(String, f64)>)> = Vec::new();
    for arch in &catalog.archetypes {
        if is_weapon_or_offhand
            && !arch.weapon_categories.is_empty()
            && !arch.weapon_categories.iter().any(|c| c == &cand_cat)
        {
            continue;
        }
        let mut raw_score = 0.0;
        let mut matched: Vec<(String, f64)> = Vec::new();
        for (stat_k, &w) in &arch.stat_weights {
            if let Some(&strength) = feats.get(stat_k) {
                let contrib = strength * w;
                if contrib >= 0.25 {
                    raw_score += contrib;
                    matched.push((stat_k.clone(), contrib));
                }
            }
        }
        if matched.is_empty() {
            continue;
        }
        matched.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let synergy_bonus = if matched.len() >= 4 {
            14.0
        } else if matched.len() == 3 {
            8.0
        } else {
            0.0
        };
        let scaled = (raw_score * 16.5 * arch.popularity_weight.clamp(0.85, 1.25)
            + synergy_bonus
            + tier_bonus)
            .clamp(0.0, 99.0);
        let score_u8 = scaled.round() as u8;
        let matched_labels: Vec<String> = matched
            .iter()
            .take(4)
            .map(|(k, _)| pretty_stat_key(k).to_string())
            .collect();
        hits.push((
            scaled,
            MetaBuildHit {
                build_id: arch.id.clone(),
                build_name: arch.name.clone(),
                defense_profile: arch.defense_profile.clone(),
                score_100: score_u8,
                matched_stats: matched_labels,
            },
            matched,
        ));
    }

    hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let top_score = hits.first().map(|h| h.1.score_100).unwrap_or(0);
    let top_trade_stat_keys: Vec<String> = hits
        .first()
        .map(|h| h.2.iter().take(4).map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();

    let top_builds: Vec<MetaBuildHit> = hits.into_iter().take(3).map(|h| h.1).collect();
    let do_not_vendor = top_score >= 65;
    let tier_label = if top_score >= 85 {
        "Jackpot Meta"
    } else if top_score >= 70 {
        "High Meta Value"
    } else if top_score >= 55 {
        "Sellable"
    } else if top_score >= 35 {
        "Niche"
    } else {
        "Low"
    }
    .to_string();

    let summary = if let Some(best) = top_builds.first() {
        if do_not_vendor {
            format!(
                "Meta Value: {} ({}/100) - Do Not Vendor",
                best.build_name, best.score_100
            )
        } else {
            format!("Best meta fit: {} ({}/100)", best.build_name, best.score_100)
        }
    } else {
        "No strong meta archetype match".to_string()
    };

    MetaValueVerdict {
        score_100: top_score,
        do_not_vendor,
        tier_label,
        summary,
        top_builds,
        matched_meta_unique: None,
        top_trade_stat_keys,
        high_tier_mod_count: high_tier_count,
    }
}

fn pretty_stat_key(k: &str) -> &'static str {
    match k {
        "life" => "Life",
        "es" => "Energy Shield",
        "evasion" => "Evasion",
        "armour" => "Armour",
        "ele_res" => "Ele Res",
        "chaos_res" => "Chaos Res",
        "move_speed" => "Move Speed",
        "all_attrs" => "Attributes",
        "spirit" => "Spirit",
        "weapon_dps" => "Weapon DPS",
        "phys_damage" => "Phys Dmg",
        "attack_speed" => "Attack Speed",
        "flat_attack_damage" => "Flat Atk Dmg",
        "cast_speed" => "Cast Speed",
        "spell_damage" => "Spell Dmg",
        "mana" => "Mana",
        "mana_regen" => "Mana Regen",
        "crit_chance" => "Crit Chance",
        "crit_damage" => "Crit Dmg",
        "lvl_spell" => "+Spell Skills",
        "lvl_minion" => "+Minion Skills",
        "lvl_projectile" => "+Proj Skills",
        "lvl_melee" => "+Melee Skills",
        "minion_damage" => "Minion Dmg",
        "lightning_damage" => "Lightning Dmg",
        "cold_damage" => "Cold Dmg",
        "fire_damage" => "Fire Dmg",
        "chaos_damage" => "Chaos Dmg",
        _ => "Meta Stat",
    }
}
