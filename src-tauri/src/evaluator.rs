//! Layer 1: Native Rust Active Character Upgrade Evaluator + Paired `poe2_sim` Combat Sim.
//! Directly calls `poe2_paste`, `poe2_moddb`, `poe2_calcs`, `poe2_sim`, and `poe2_search`
//! in-process for sub-millisecond evaluation.

use std::sync::OnceLock;
use std::time::Instant;

use poe2_moddb::{
    eval_delta, monster_hit_chance, BaselineOutputs, BuildSnapshot, CandidateDelta,
    CompiledBuildDag, ConversionMatrix, DagParams, DeltaScratch, EvalContext, EvalStatus, Mod,
    ModDB, ModFlag, ModType, SkillMeta, WellKnownStats, DAG_OUT_COUNT, DAG_PARAM_COUNT,
};
use poe2_paste::{parse_clipboard_item, ParsedItem, TemplateTable};
use poe2_search::{
    compute_real_combat_fitness, default_boss_params, default_map_params, run_real_combat_sim,
    EvalStats, Playstyle,
};

use crate::models::{
    ActiveUpgradeVerdict, BuildBreakerWarning, CharacterProfile, CombatSimDeltaView,
    CraftPotentialView, EquippedSlot, ModLineView, ParsedItemSummary, RollRangeView, StatDeltas,
};

const POE2_BASE_MOVE_MPS: f64 = 3.8;

// [map_hp_mult, map_hit_mult, map_sc_mdmg, boss_hp_mult, boss_hit_mult, enemy_accuracy]
const TIER_PRESET_SCALES: [[f64; 6]; 4] = [
    [1.00, 1.00, 1.00, 1.00, 1.00, 1200.0], // 0: T15 Juiced
    [0.22, 0.55, 0.85, 0.25, 0.55, 750.0],  // 1: Early Maps
    [0.04, 0.28, 0.70, 0.06, 0.28, 420.0],  // 2: Campaign
    [1.35, 1.00, 1.25, 1.75, 1.20, 1550.0], // 3: Pinnacle Uber
];

#[derive(Copy, Clone)]
struct ModeWeights {
    dps_w: f64,
    ehp_w: f64,
    playstyle: Playstyle,
}

fn mode_weights(mode: &str) -> ModeWeights {
    match mode.to_ascii_lowercase().as_str() {
        "dps" => ModeWeights {
            dps_w: 0.85,
            ehp_w: 0.15,
            playstyle: Playstyle::Softcore,
        },
        "hc" => ModeWeights {
            dps_w: 0.35,
            ehp_w: 0.65,
            playstyle: Playstyle::Hardcore,
        },
        _ => ModeWeights {
            dps_w: 0.65,
            ehp_w: 0.35,
            playstyle: Playstyle::Balanced,
        },
    }
}

fn resolve_tier(profile: &CharacterProfile, req: &str) -> Option<(usize, &'static str, &'static str)> {
    match req.to_ascii_lowercase().as_str() {
        "off" => None,
        "campaign" => Some((2, "Campaign", "Campaign (Lv 40-64)")),
        "early" => Some((1, "Early Map", "Early Maps (T1-T5)")),
        "t15" => Some((0, "T15", "T15 Juiced")),
        "uber" => Some((3, "Pinnacle", "Pinnacle Uber")),
        _ => {
            if profile.level > 0 && profile.level < 40 {
                None
            } else if profile.level < 65 {
                Some((2, "Campaign", "Campaign (Lv 40-64)"))
            } else if profile.level < 80 {
                Some((1, "Early Map", "Early Maps (T1-T5)"))
            } else {
                Some((0, "T15", "T15 Juiced"))
            }
        }
    }
}

pub fn infer_trade_category(slot_name: &str, item: &ParsedItem) -> Option<String> {
    match slot_name {
        "Body Armour" => return Some("armour.chest".to_string()),
        "Helmet" => return Some("armour.helmet".to_string()),
        "Gloves" => return Some("armour.gloves".to_string()),
        "Boots" => return Some("armour.boots".to_string()),
        "Amulet" => return Some("accessory.amulet".to_string()),
        "Ring 1" | "Ring 2" | "Ring 3" => return Some("accessory.ring".to_string()),
        "Belt" => return Some("accessory.belt".to_string()),
        _ => {}
    }
    let combined = format!(
        "{} {} {}",
        item.item_class, item.item_type, item.base_name
    )
    .to_ascii_lowercase();
    let checks: &[(&str, &str)] = &[
        ("body armour", "armour.chest"),
        ("helmet", "armour.helmet"),
        ("gloves", "armour.gloves"),
        ("boots", "armour.boots"),
        ("amulet", "accessory.amulet"),
        ("ring", "accessory.ring"),
        ("belt", "accessory.belt"),
        ("jewel", "jewel"),
        ("buckler", "armour.buckler"),
        ("shield", "armour.shield"),
        ("targe", "armour.shield"),
        ("quiver", "armour.quiver"),
        ("focus", "armour.focus"),
        ("foci", "armour.focus"),
        ("quarterstaff", "weapon.warstaff"),
        ("quarterstaves", "weapon.warstaff"),
        ("crossbow", "weapon.crossbow"),
        ("bow", "weapon.bow"),
        ("wand", "weapon.wand"),
        ("sceptre", "weapon.sceptre"),
        ("staff", "weapon.staff"),
        ("staves", "weapon.staff"),
        ("spear", "weapon.spear"),
        ("flail", "weapon.flail"),
        ("talisman", "weapon.talisman"),
        ("trap", "weapon.trap"),
        ("two hand mace", "weapon.twomace"),
        ("mace", "weapon.onemace"),
        ("two hand sword", "weapon.twosword"),
        ("sword", "weapon.onesword"),
        ("two hand axe", "weapon.twoaxe"),
        ("axe", "weapon.oneaxe"),
        ("dagger", "weapon.dagger"),
        ("claw", "weapon.claw"),
    ];
    for &(needle, cat) in checks {
        if combined.contains(needle) {
            return Some(cat.to_string());
        }
    }
    None
}

pub fn infer_candidate_slots(item: &ParsedItem, equipped: &[EquippedSlot]) -> Vec<String> {
    let has_slot = |s: &str| equipped.iter().any(|e| e.slot == s);
    let pick_all = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .filter(|&&n| has_slot(n))
            .map(|&n| n.to_string())
            .collect()
    };
    let cat = infer_trade_category("", item).unwrap_or_default();
    match cat.as_str() {
        "accessory.ring" => pick_all(&["Ring 1", "Ring 2", "Ring 3"]),
        "accessory.amulet" => pick_all(&["Amulet"]),
        "accessory.belt" => pick_all(&["Belt"]),
        "armour.helmet" => pick_all(&["Helmet"]),
        "armour.chest" => pick_all(&["Body Armour"]),
        "armour.gloves" => pick_all(&["Gloves"]),
        "armour.boots" => pick_all(&["Boots"]),
        "armour.shield" | "armour.buckler" | "armour.focus" | "armour.quiver" => {
            pick_all(&["Weapon 2", "Weapon 2 Swap"])
        }
        "jewel" => equipped
            .iter()
            .filter(|e| e.slot.to_ascii_lowercase().contains("jewel"))
            .map(|e| e.slot.clone())
            .collect(),
        c if c.starts_with("weapon.") || item.weapon_data.is_some() => {
            let is_offhand_slot = |slot_name: &str| {
                equipped
                    .iter()
                    .find(|e| e.slot == slot_name)
                    .map(|s| {
                        let t = format!("{} {}", s.base, s.raw).to_ascii_lowercase();
                        t.contains("shield")
                            || t.contains("buckler")
                            || t.contains("quiver")
                            || t.contains("focus")
                            || t.contains("targe")
                    })
                    .unwrap_or(false)
            };
            let mut out = Vec::new();
            if has_slot("Weapon 1") {
                out.push("Weapon 1".to_string());
            }
            if has_slot("Weapon 2") && !is_offhand_slot("Weapon 2") {
                out.push("Weapon 2".to_string());
            }
            if has_slot("Weapon 1 Swap") {
                out.push("Weapon 1 Swap".to_string());
            }
            if has_slot("Weapon 2 Swap") && !is_offhand_slot("Weapon 2 Swap") {
                out.push("Weapon 2 Swap".to_string());
            }
            out
        }
        _ => Vec::new(),
    }
}

fn normalize_item_type_key(item: &ParsedItem) -> String {
    let primary = if !item.item_type.trim().is_empty() {
        item.item_type.trim()
    } else {
        item.item_class.trim()
    };
    primary.to_ascii_lowercase()
}

/// Resolve candidate equipped slots with Weapon Set I vs Set II disambiguation.
/// When both Set I (`Weapon 1`/`Weapon 2`) and Set II (`Weapon 1 Swap`/`Weapon 2 Swap`)
/// are equipped, automatically compare against whichever set matches the candidate's
/// weapon/offhand class (e.g. a 1H Mace matches Set II 1H Mace instead of Set I 2H Maul).
/// If both sets or neither set match, prefer Set I.
pub fn resolve_candidate_slots<'a>(
    tbl: &TemplateTable,
    cand: &ParsedItem,
    equipped: &'a [EquippedSlot],
) -> Vec<(&'a EquippedSlot, ParsedItem)> {
    let candidate_names = infer_candidate_slots(cand, equipped);
    let mut resolved: Vec<(&EquippedSlot, ParsedItem)> = candidate_names
        .iter()
        .filter_map(|name| {
            equipped
                .iter()
                .find(|e| e.slot == *name)
                .map(|eq| (eq, parse_clipboard_item(tbl, &eq.raw)))
        })
        .collect();

    if resolved.len() > 1 {
        let has_set1 = resolved
            .iter()
            .any(|(eq, _)| eq.slot == "Weapon 1" || eq.slot == "Weapon 2");
        let has_set2 = resolved
            .iter()
            .any(|(eq, _)| eq.slot == "Weapon 1 Swap" || eq.slot == "Weapon 2 Swap");
        if has_set1 && has_set2 {
            let cand_type = normalize_item_type_key(cand);
            let cand_cat = infer_trade_category("", cand);
            let is_exact_match = |old: &ParsedItem| -> bool {
                (!cand_type.is_empty() && normalize_item_type_key(old) == cand_type)
                    || (cand_cat.is_some() && infer_trade_category("", old) == cand_cat)
            };
            let set1_has_match = resolved
                .iter()
                .any(|(eq, old)| !eq.slot.ends_with("Swap") && is_exact_match(old));
            let set2_has_match = resolved
                .iter()
                .any(|(eq, old)| eq.slot.ends_with("Swap") && is_exact_match(old));

            if set2_has_match && !set1_has_match {
                resolved.retain(|(eq, old)| eq.slot.ends_with("Swap") && is_exact_match(old));
            } else if set1_has_match {
                resolved.retain(|(eq, old)| !eq.slot.ends_with("Swap") && is_exact_match(old));
            } else {
                resolved.retain(|(eq, _)| !eq.slot.ends_with("Swap"));
            }
        }
    }

    resolved
}

pub fn summarize_parsed_item(item: &ParsedItem) -> ParsedItemSummary {
    let category = infer_trade_category("", item);
    let mod_lines = item
        .matched_lines
        .iter()
        .map(|ml| ModLineView {
            line: ml.raw_line.clone(),
            source: ml.source.as_str().to_string(),
            affix_slot: ml.affix_slot.map(|s| s.as_str().to_string()),
            affix_name: ml.affix_name.clone(),
            tier: ml.tier,
            affix_tags: ml.affix_tags.clone(),
            roll_ranges: ml
                .roll_ranges
                .iter()
                .map(|r| RollRangeView {
                    value: r.value,
                    min: r.min,
                    max: r.max,
                    roll_pct: round1(r.roll_pct()),
                })
                .collect(),
            is_local_only: ml.is_local_only,
        })
        .collect();

    ParsedItemSummary {
        item_class: item.item_class.clone(),
        rarity: item.rarity.as_str().to_string(),
        name: if item.name.is_empty() {
            item.base_name.clone()
        } else {
            item.name.clone()
        },
        base_name: item.base_name.clone(),
        item_type: item.item_type.clone(),
        category,
        item_level: item.item_level,
        quality: item.quality,
        sockets: item.socket_count,
        runes_count: item.runes.len(),
        corrupted: item.corrupted,
        mirrored: item.mirrored,
        fractured: item.fractured,
        desecrated: item.desecrated,
        has_advanced_mod_info: item.has_advanced_mod_info,
        prefix_count: item.prefix_count,
        suffix_count: item.suffix_count,
        open_prefixes: item.open_prefixes,
        open_suffixes: item.open_suffixes,
        weapon_dps: item.weapon_data.as_ref().map(|w| round1(w.total_dps)),
        phys_dps: item.weapon_data.as_ref().map(|w| round1(w.phys_dps)),
        ele_dps: item.weapon_data.as_ref().map(|w| round1(w.ele_dps)),
        armour: item.armour_data.as_ref().map(|a| a.armour),
        evasion: item.armour_data.as_ref().map(|a| a.evasion),
        energy_shield: item.armour_data.as_ref().map(|a| a.energy_shield),
        spirit: item.spirit,
        req_level: item.requirements.level,
        req_str: item.requirements.str_req,
        req_dex: item.requirements.dex_req,
        req_int: item.requirements.int_req,
        mod_lines,
        unrecognized_lines: item.unrecognized_lines.clone(),
    }
}

#[derive(Default)]
struct ItemCombatExtras {
    move_speed_pct: f64,
    speed_inc_pct: f64,
    mana_flat: f64,
    mana_inc_pct: f64,
    life_regen_flat: f64,
    life_regen_inc_pct: f64,
    block_flat: f64,
}

fn extract_combat_extras(
    table: &TemplateTable,
    item: &ParsedItem,
    is_attack: bool,
    is_spell: bool,
) -> ItemCombatExtras {
    let mut out = ItemCombatExtras::default();
    if let Some(ref ad) = item.armour_data {
        out.block_flat += ad.block_chance;
        out.move_speed_pct -= ad.movement_penalty * 100.0;
    }
    for m in &item.mods {
        if m.tag_len > 0 || m.value == 0.0 {
            continue;
        }
        let sname = table.stat_name(m.stat_id);
        match (sname, m.kind()) {
            ("MovementSpeed", ModType::Inc | ModType::Base) => out.move_speed_pct += m.value,
            ("Speed", ModType::Inc) => {
                let fl = m.flags;
                let applies = fl == 0
                    || (is_attack && (fl & ModFlag::Attack) != 0)
                    || (is_spell && ((fl & ModFlag::Spell) != 0 || (fl & 16) != 0));
                if applies {
                    out.speed_inc_pct += m.value;
                }
            }
            ("Mana", ModType::Base) => out.mana_flat += m.value,
            ("Mana", ModType::Inc) => out.mana_inc_pct += m.value,
            ("LifeRegen", ModType::Base) => out.life_regen_flat += m.value,
            ("LifeRegen", ModType::Inc) => out.life_regen_inc_pct += m.value,
            ("BlockChance", ModType::Base) => out.block_flat += m.value,
            ("Int" | "AllAttributes", ModType::Base) => out.mana_flat += m.value * 2.0,
            _ => {}
        }
    }
    out
}

fn accumulate_item_into_dag(
    tbl: &TemplateTable,
    item: &ParsedItem,
    sign: f64,
    is_attack: bool,
    is_spell: bool,
    params: &mut [f64; DAG_PARAM_COUNT],
    res_deltas: &mut [f64; 4],
    attr_deltas: &mut [f64; 3],
    extra_mods: &mut Vec<Mod>,
) {
    if let Some(ref ad) = item.armour_data {
        params[DagParams::D_ARMOUR_FLAT] += sign * ad.armour;
        params[DagParams::D_EVASION_FLAT] += sign * ad.evasion;
        params[DagParams::D_ES_FLAT] += sign * ad.energy_shield;
    }
    if let Some(sp) = item.spirit {
        params[DagParams::D_SPIRIT_FLAT] += sign * (sp as f64);
    }

    let skill_flags = (if is_attack { ModFlag::Attack } else { 0 })
        | (if is_spell { ModFlag::Spell } else { 0 })
        | ModFlag::Hit;

    for m in &item.mods {
        let mut sm = *m;
        sm.value *= sign;
        extra_mods.push(sm);

        if m.tag_len > 0 || (m.flags != 0 && (skill_flags & m.flags) != m.flags) {
            continue;
        }
        let sname = tbl.stat_name(m.stat_id);
        let v = m.value * sign;
        match (sname, m.kind()) {
            ("Life", ModType::Base) => params[DagParams::D_LIFE_FLAT] += v,
            ("Life", ModType::Inc) => params[DagParams::D_LIFE_INC_PCT] += v,
            ("EnergyShield", ModType::Base) => params[DagParams::D_ES_FLAT] += v,
            ("EnergyShield", ModType::Inc) => params[DagParams::D_ES_INC_PCT] += v,
            ("Armour", ModType::Base) => params[DagParams::D_ARMOUR_FLAT] += v,
            ("Armour", ModType::Inc) => params[DagParams::D_ARMOUR_INC_PCT] += v,
            ("Evasion", ModType::Base) => params[DagParams::D_EVASION_FLAT] += v,
            ("Evasion", ModType::Inc) => params[DagParams::D_EVASION_INC_PCT] += v,
            ("Defences", ModType::Inc) => {
                params[DagParams::D_ARMOUR_INC_PCT] += v;
                params[DagParams::D_EVASION_INC_PCT] += v;
                params[DagParams::D_ES_INC_PCT] += v;
            }
            (
                "Damage" | "PhysicalDamage" | "ElementalDamage" | "FireDamage" | "ColdDamage"
                | "LightningDamage" | "ChaosDamage",
                ModType::Inc,
            ) => params[DagParams::D_DMG_INC_PCT] += v,
            ("Damage", ModType::More) => {
                let factor = 1.0 + v * 0.01;
                if factor > 0.01 {
                    params[DagParams::D_DMG_MORE_FACTOR] *= factor;
                }
            }
            ("CritChance", ModType::Inc) => params[DagParams::D_CRIT_INC_PCT] += v,
            ("CritMultiplier", ModType::Base) => params[DagParams::D_CRIT_MULT_ADD] += v * 0.01,
            ("Speed", ModType::Inc) => params[DagParams::D_SPEED_INC_PCT] += v,
            ("Spirit", ModType::Base) => params[DagParams::D_SPIRIT_FLAT] += v,
            ("ManaRegen" | "ManaRecoveryRate" | "ManaRegenRecovery", ModType::Inc) => {
                params[DagParams::D_MANA_REGEN_INC_PCT] += v;
            }
            ("FireResist", ModType::Base) => res_deltas[0] += v,
            ("ColdResist", ModType::Base) => res_deltas[1] += v,
            ("LightningResist", ModType::Base) => res_deltas[2] += v,
            ("ChaosResist", ModType::Base) => res_deltas[3] += v,
            ("ElementalResist", ModType::Base) => {
                res_deltas[0] += v;
                res_deltas[1] += v;
                res_deltas[2] += v;
                params[DagParams::D_ALL_RES] += v;
            }
            ("Str", ModType::Base) => {
                attr_deltas[0] += v;
                params[DagParams::D_LIFE_FLAT] += v * 2.0;
            }
            ("Dex", ModType::Base) => attr_deltas[1] += v,
            ("Int", ModType::Base) => attr_deltas[2] += v,
            ("AllAttributes", ModType::Base) => {
                attr_deltas[0] += v;
                attr_deltas[1] += v;
                attr_deltas[2] += v;
                params[DagParams::D_LIFE_FLAT] += v * 2.0;
            }
            _ => {}
        }
    }
}

static WELL_KNOWN_CACHE: OnceLock<WellKnownStats> = OnceLock::new();

fn make_snapshot(tbl: &TemplateTable, profile: &CharacterProfile) -> BuildSnapshot {
    let s = &profile.stats;
    let mut b = BaselineOutputs::default();
    b.life = s.life.max(1.0);
    b.energy_shield = s.energy_shield.max(0.0);
    b.armour = s.armour.max(0.0);
    b.evasion = s.evasion.max(0.0);
    b.spirit = s.spirit;
    b.spirit_unreserved = profile.combat.spirit_unreserved.unwrap_or(s.spirit);
    b.mana_regen_recovery = s.mana_regen.max(0.0);
    b.total_dps = s.total_dps.max(1.0);
    b.combined_dps = b.total_dps;
    b.crit_chance = s.crit_chance;
    b.crit_multiplier = s.crit_multiplier.max(1.0);
    b.accuracy_hit_chance = 100.0;
    b.hit_chance = 100.0;
    b.resist = [0.0, s.lightning_res, s.cold_res, s.fire_res, s.chaos_res];
    b.resist_total = b.resist;
    b.enemy_damage = [2500.0, 0.0, 0.0, 0.0, 0.0];
    b.total_ehp = b.life + b.energy_shield;

    let mut sm = SkillMeta::default();
    sm.base_crit = s.base_crit.max(0.0);
    sm.is_attack = s.is_attack != 0;
    sm.is_spell = s.is_spell != 0;
    sm.conversion = ConversionMatrix::default();

    let stats = WELL_KNOWN_CACHE
        .get_or_init(|| WellKnownStats::resolve(&tbl.decoded.stat_names))
        .clone();
    BuildSnapshot {
        stat_names: Vec::new(),
        stats,
        player_db: ModDB::default(),
        skill_db: ModDB::default(),
        enemy_db: ModDB::default(),
        ctx: EvalContext::default(),
        skill_meta: sm,
        baseline: b,
        keystones: Vec::new(),
    }
}

fn sum_attr(tbl: &TemplateTable, item: Option<&ParsedItem>, stat: &str) -> f64 {
    let Some(it) = item else { return 0.0 };
    it.mods
        .iter()
        .filter(|m| {
            m.kind() == ModType::Base
                && (tbl.stat_name(m.stat_id) == stat
                    || tbl.stat_name(m.stat_id) == "AllAttributes")
        })
        .map(|m| m.value)
        .sum()
}

fn detect_breakers(
    tbl: &TemplateTable,
    cand: &ParsedItem,
    old: Option<&ParsedItem>,
    res_deltas: [f64; 4],
    d_spirit: f64,
    profile: &CharacterProfile,
    exact: Option<(&serde_json::Value, &serde_json::Value)>,
) -> Vec<BuildBreakerWarning> {
    let mut warnings = Vec::new();
    let r = &profile.resistances;
    for (elem, delta, cur, over) in [
        ("Fire", res_deltas[0], r.fire, r.fire_overcap),
        ("Cold", res_deltas[1], r.cold, r.cold_overcap),
        ("Lightning", res_deltas[2], r.lightning, r.lightning_overcap),
    ] {
        if delta < 0.0 {
            let eff = exact.and_then(|(_, a)| a[format!("{elem}Resist")].as_f64()).unwrap_or(cur + over + delta);
            let cap = exact.and_then(|(_, a)| a[format!("{elem}ResistMax")].as_f64()).unwrap_or(75.0);
            if eff < cap {
                warnings.push(BuildBreakerWarning {
                    severity: if eff < 65.0 { "high" } else { "medium" }.to_string(),
                    code: format!("res_{}", elem.to_ascii_lowercase()),
                    label: format!("{} Res -> {}%", elem, eff.round() as i32),
                    detail: format!(
                        "Loses {}% {} Resistance (drops below {cap}% cap).",
                        delta.abs().round() as i32,
                        elem
                    ),
                });
            }
        }
    }

    if res_deltas[3] <= -15.0 {
        let next_chaos = exact.and_then(|(_, a)| a["ChaosResist"].as_f64())
            .unwrap_or(r.chaos + r.chaos_overcap + res_deltas[3]).round() as i32;
        warnings.push(BuildBreakerWarning {
            severity: if next_chaos < 25 { "medium" } else { "low" }.to_string(),
            code: "res_chaos".to_string(),
            label: format!("Chaos Res {}%", res_deltas[3].round() as i32),
            detail: format!("Drops Chaos Resistance to ~{}%.", next_chaos),
        });
    }

    if d_spirit < 0.0 && exact.is_none_or(|(_, a)| a["SpiritUnreserved"].as_f64().unwrap_or(-1.0) < 0.0) {
        warnings.push(BuildBreakerWarning {
            severity: "high".to_string(),
            code: "spirit_loss".to_string(),
            label: format!("Spirit {}", d_spirit.round() as i32),
            detail: format!(
                "Loses {} Spirit and may disable active Spirit buffs.",
                d_spirit.abs().round() as i32
            ),
        });
    }

    let a = &profile.attributes;
    for (label, stat, item_req, cur_val, build_req) in [
        ("Str", "Str", cand.requirements.str_req as f64, a.str, a.req_str),
        ("Dex", "Dex", cand.requirements.dex_req as f64, a.dex, a.req_dex),
        ("Int", "Int", cand.requirements.int_req as f64, a.int, a.req_int),
    ] {
        let cur_val = exact.and_then(|(b, _)| b[stat].as_f64()).or(cur_val);
        let build_req = exact.and_then(|(_, a)| a[format!("Req{stat}")].as_f64()).or(build_req);
        let delta = if let Some((b, a)) = exact {
            a[stat].as_f64().unwrap_or_default() - b[stat].as_f64().unwrap_or_default()
        } else { sum_attr(tbl, Some(cand), stat) - sum_attr(tbl, old, stat) };
        if let Some(cur) = cur_val {
            let next_v = cur + delta;
            if item_req > 0.0 && next_v < item_req {
                warnings.push(BuildBreakerWarning {
                    severity: "high".to_string(),
                    code: format!("req_{}", label.to_ascii_lowercase()),
                    label: format!("Needs {} {} (have {})", item_req as i32, label, next_v.round() as i32),
                    detail: format!(
                        "Cannot equip without +{} more {}.",
                        (item_req - next_v).ceil() as i32,
                        label
                    ),
                });
            } else if delta < 0.0 || exact.is_some() {
                if let Some(breq) = build_req {
                    if next_v < breq {
                        warnings.push(BuildBreakerWarning {
                            severity: "high".to_string(),
                            code: format!("gem_req_{}", label.to_ascii_lowercase()),
                            label: format!("{} {} (below req {})", delta.round() as i32, label, breq as i32),
                            detail: format!("Drops below build {} requirement ({}).", label, breq as i32),
                        });
                    }
                }
            }
        }
    }

    if profile.level > 0 && cand.requirements.level > profile.level {
        warnings.push(BuildBreakerWarning {
            severity: "high".to_string(),
            code: "req_level".to_string(),
            label: format!("Req Lv {} (> Lv {})", cand.requirements.level, profile.level),
            detail: format!("Requires character level {}.", cand.requirements.level),
        });
    }

    warnings
}

fn exact_phys_max_hit(pool: f64, armour: f64) -> f64 {
    let p = pool.max(1.0);
    let a = armour.max(0.0);
    if a <= 0.0 {
        return p;
    }
    let raw = 0.5 * (p + (p * p + 0.4 * a * p).sqrt());
    raw.min(p * 10.0)
}

#[allow(clippy::too_many_arguments)]
fn run_paired_combat_sim(
    profile: &CharacterProfile,
    dps_pct: f64,
    deltas: &StatDeltas,
    cand_ex: &ItemCombatExtras,
    old_ex: &ItemCombatExtras,
    weapon_aps_ratio: f64,
    mode: &str,
    tier_req: &str,
    snapshots: Option<(&serde_json::Value, &serde_json::Value, &str)>,
) -> Option<CombatSimDeltaView> {
    let (preset, tier_label, tier_full) = resolve_tier(profile, tier_req)?;
    let t0 = Instant::now();
    let cfg = mode_weights(mode);

    let s = &profile.stats;
    let r = &profile.resistances;
    let c = &profile.combat;

    let life = s.life.max(1.0);
    let es = s.energy_shield.max(0.0);
    let mana = c.mana.unwrap_or(500.0).max(0.0);
    let armour = s.armour.max(0.0);
    let evasion = s.evasion.max(0.0);
    let dps = s.total_dps.max(1.0);

    let is_ci = c.chaos_immune || (life <= 1.5 && es > 100.0);
    let mom_frac = if c.has_mom && !is_ci { 1.0 } else { 0.0 };
    let has_real_mana = c.has_real_mana && !c.blood_magic && c.mana_cost.unwrap_or(0.0) > 0.0 && mana > 0.0;

    let fire_cap = r.fire.clamp(75.0, 90.0);
    let cold_cap = r.cold.clamp(75.0, 90.0);
    let light_cap = r.lightning.clamp(75.0, 90.0);
    let chaos_cap = r.chaos.clamp(75.0, 90.0);

    let base_fire = r.fire.min(fire_cap);
    let base_cold = r.cold.min(cold_cap);
    let base_light = r.lightning.min(light_cap);
    let base_chaos = if is_ci { 100.0 } else { r.chaos.min(chaos_cap) };

    let sc = TIER_PRESET_SCALES[preset];
    let enemy_acc = sc[5];

    let mut boss_base = default_boss_params();
    let mut map_base = default_map_params();
    map_base.mob_hp *= sc[0];
    map_base.rare_hp *= sc[0];
    map_base.pack_hit *= sc[1];
    map_base.rare_burst_hit *= sc[1];
    map_base.sc_mdmg = sc[2];
    boss_base.boss_hp *= sc[3];
    boss_base.damage_required = boss_base.boss_hp;
    boss_base.base_phys_hit *= sc[4];
    boss_base.base_ele_hit *= sc[4];
    boss_base.base_chaos_hit *= sc[4];
    boss_base.slam_phys *= sc[4];
    boss_base.slam_ele *= sc[4];
    boss_base.slam_chaos *= sc[4];
    boss_base.arena_dot_eff_ps *= sc[4];

    let base_move_mod = c.move_speed_mod.unwrap_or(1.15);
    let base_life_regen = c.life_regen.unwrap_or(life * 0.02).max(0.0);
    let base_es_recharge = c.es_recharge.unwrap_or(es * 0.125).max(0.0);
    let base_mana_regen = s.mana_regen.max(0.0);
    let base_mana_cost = if has_real_mana { c.mana_cost.unwrap_or(0.0) } else { 0.0 };
    let base_speed = c.speed.unwrap_or(2.0).max(0.25);
    let base_block = c.block_chance.unwrap_or(0.0).clamp(0.0, 90.0);
    let spell_block = c.spell_block_chance.unwrap_or(0.0).clamp(0.0, 90.0);
    let deflect = c.deflect_chance.unwrap_or(0.0).clamp(0.0, 95.0);
    let base_spirit = c.spirit_unreserved.unwrap_or(s.spirit);

    let run_one = |row_dps: f64,
                   row_life: f64,
                   row_es: f64,
                   row_mana: f64,
                   row_armour: f64,
                   row_evasion: f64,
                   f_res: f64,
                   c_res: f64,
                   l_res: f64,
                   ch_res: f64,
                   row_block: f64,
                   row_lregen: f64,
                   row_esr: f64,
                   row_mregen: f64,
                   row_speed: f64,
                   row_mps: f64,
                   row_spirit: f64, candidate: bool| {
        // Both trials get absolute PoB outputs. Never apply the estimated item deltas again.
        let get = |key: &str, fallback: f64| snapshots.and_then(|(b,a,_)|
            (if candidate {a} else {b})[key].as_f64()).unwrap_or(fallback);
        let row_dps = get(snapshots.map_or("", |s| s.2), row_dps);
        let row_life = get("Life",row_life);
        let row_es = get("EnergyShield",row_es);
        let row_mana = get("Mana",row_mana);
        let row_armour = get("Armour",row_armour);
        let row_evasion = get("Evasion",row_evasion);
        let f_res = get("FireResist",f_res);
        let c_res = get("ColdResist",c_res);
        let l_res = get("LightningResist",l_res);
        let ch_res = get("ChaosResist",ch_res);
        let row_block = get("EffectiveBlockChance",row_block);
        let spell_block = get("EffectiveSpellBlockChance",spell_block);
        let deflect = get("DeflectChance",deflect);
        let row_lregen = get("LifeRegenRecovery",row_lregen);
        let row_esr = get("EnergyShieldRecharge",row_esr);
        let row_mregen = get("ManaRegenRecovery",row_mregen);
        let row_speed = get("Speed",row_speed);
        let row_mps = POE2_BASE_MOVE_MPS * get("EffectiveMovementSpeedMod",row_mps / POE2_BASE_MOVE_MPS);
        let row_spirit = get("SpiritUnreserved",row_spirit);
        let mom_frac = get("sharedMindOverMatter",mom_frac * 100.0) / 100.0;
        let base_mana_cost = get("ManaCost", if snapshots.is_some() {0.0} else {base_mana_cost});
        let has_real_mana = base_mana_cost > 0.0 && row_mana > 0.0;
        let is_ci = if snapshots.is_some() { row_life <= 1.5 && row_es > 100.0 } else { is_ci };
        let pool = (row_life + row_es + mom_frac * row_mana).max(1.0);
        let worst_ele = f_res.min(c_res.min(l_res));
        let ele_mult = (1.0 - worst_ele / 100.0).max(0.05);
        let chaos_mult = (1.0 - ch_res / 100.0).max(0.05);
        let phys_mh = exact_phys_max_hit(pool, row_armour);
        let ele_mh = pool / ele_mult;
        let chaos_mh = if is_ci { 1e9 } else { pool / chaos_mult };
        let evade_ch = if row_evasion > 0.0 {
            (100.0 - monster_hit_chance(row_evasion, enemy_acc)).clamp(0.0, 95.0)
        } else {
            0.0
        };

        let phys_mh = get("PhysicalMaximumHitTaken",phys_mh);
        let ele_mh = get("FireMaximumHitTaken",ele_mh).min(get("ColdMaximumHitTaken",ele_mh))
            .min(get("LightningMaximumHitTaken",ele_mh));
        let chaos_mh = get("ChaosMaximumHitTaken",chaos_mh);
        let stats = EvalStats {
            dps: row_dps.max(1.0),
            ehp: get("TotalEHP",phys_mh.min(ele_mh)),
            life: row_life,
            mana: row_mana,
            es: row_es,
            armour: row_armour,
            evasion: row_evasion,
            phys_max_hit: phys_mh,
            ele_max_hit: ele_mh,
            chaos_max_hit: chaos_mh,
            resists: [0.0, l_res, c_res, f_res, ch_res],
            block_chance: row_block,
            deflect_chance: deflect,
            evade_chance: get("EvadeChance",evade_ch),
            spirit: row_spirit.max(0.0),
            spirit_unreserved: row_spirit,
            mana_regen: row_mregen,
            mana_cost: base_mana_cost,
            speed: row_speed,
            crit_chance: get("CritChance",s.crit_chance),
            crit_mult: get("CritMultiplier",s.crit_multiplier),
            hit_chance: get("HitChance",100.0),
            ..EvalStats::default()
        };

        let mut bp = boss_base;
        bp.mom_frac = mom_frac;
        bp.blood_magic = if !has_real_mana { 1 } else { 0 };
        bp.spell_block_p = spell_block / 100.0;
        bp.life_regen_tick = row_lregen * bp.dt;
        bp.es_recharge_ps = row_esr;
        bp.max_es = row_es;
        bp.es_cap = row_es;
        bp.life_flask_at = 0.55 * row_life;
        bp.mana_flask_at = 0.35 * row_mana;

        let mut mp = map_base;
        mp.mom_frac = mom_frac;
        mp.uses_mana = if has_real_mana { 1 } else { 0 };
        mp.move_mps = row_mps;
        mp.passive_life_regen = row_lregen;
        mp.es_recharge_map_ps = row_esr;
        mp.max_es = row_es;
        mp.es_cap = row_es;
        mp.spell_block_p = spell_block / 100.0;

        // 8 boss + 10 map trials run in ~0.35 ms natively on x86_64 release!
        let mut sim = run_real_combat_sim(&stats, &bp, &mp, &[], 8, 10, 2026);
        if !has_real_mana {
            sim.mana_uptime = 1.0;
        }
        sim.sim_fitness = compute_real_combat_fitness(&stats, &sim, cfg.playstyle);
        sim
    };

    let base_sim = run_one(
        dps,
        life,
        es,
        mana,
        armour,
        evasion,
        base_fire,
        base_cold,
        base_light,
        base_chaos,
        base_block,
        base_life_regen,
        base_es_recharge,
        base_mana_regen,
        base_speed,
        (POE2_BASE_MOVE_MPS * base_move_mod).max(2.0),
        base_spirit, false,
    );

    let d_mana_flat = cand_ex.mana_flat - old_ex.mana_flat;
    let d_mana_inc = cand_ex.mana_inc_pct - old_ex.mana_inc_pct;
    let cand_life = if is_ci { 1.0 } else { (life + deltas.life).max(1.0) };
    let cand_es = (es + deltas.es).max(0.0);
    let cand_mana = ((mana + d_mana_flat) * (1.0 + d_mana_inc / 100.0)).max(0.0);
    let cand_fire = (r.fire + r.fire_overcap + deltas.fire_res).clamp(-60.0, fire_cap);
    let cand_cold = (r.cold + r.cold_overcap + deltas.cold_res).clamp(-60.0, cold_cap);
    let cand_light = (r.lightning + r.lightning_overcap + deltas.lightning_res).clamp(-60.0, light_cap);
    let cand_chaos = if is_ci {
        100.0
    } else {
        (r.chaos + r.chaos_overcap + deltas.chaos_res).clamp(-60.0, chaos_cap)
    };
    let d_speed_inc = cand_ex.speed_inc_pct - old_ex.speed_inc_pct;
    let mut speed_mult = (1.0 + d_speed_inc / 100.0).max(0.25);
    if weapon_aps_ratio > 0.0 {
        speed_mult *= weapon_aps_ratio;
    }
    let cand_speed = (base_speed * speed_mult).max(0.25);
    let cand_move_mod = (base_move_mod + deltas.move_speed / 100.0).max(0.5);
    let cand_lregen = ((base_life_regen + (cand_ex.life_regen_flat - old_ex.life_regen_flat))
        * (1.0 + (cand_ex.life_regen_inc_pct - old_ex.life_regen_inc_pct) / 100.0))
        .max(0.0);
    let cand_esr = if es > 0.0 {
        base_es_recharge * (cand_es / es)
    } else {
        cand_es * 0.125
    };

    let cand_sim = run_one(
        (dps * (1.0 + dps_pct / 100.0)).max(1.0),
        cand_life,
        cand_es,
        cand_mana,
        (armour + deltas.armour).max(0.0),
        (evasion + deltas.evasion).max(0.0),
        cand_fire,
        cand_cold,
        cand_light,
        cand_chaos,
        (base_block + (cand_ex.block_flat - old_ex.block_flat)).clamp(0.0, 90.0),
        cand_lregen,
        cand_esr,
        (base_mana_regen + deltas.mana_regen).max(0.0),
        cand_speed,
        (POE2_BASE_MOVE_MPS * cand_move_mod).max(2.0),
        base_spirit + deltas.spirit, true,
    );
    let has_real_mana = snapshots.map_or(has_real_mana, |(b,a,_)|
        [b,a].iter().any(|s| s["ManaCost"].as_f64().unwrap_or_default() > 0.0));

    let surv_pct = round1(cand_sim.map_survival_rate * 100.0);
    let d_surv = round1((cand_sim.map_survival_rate - base_sim.map_survival_rate) * 100.0);
    let mph = round1(cand_sim.maps_per_hour);
    let d_mph = round1(cand_sim.maps_per_hour - base_sim.maps_per_hour);
    let ttk = round1(cand_sim.boss_ttk);
    let d_ttk = round1(cand_sim.boss_ttk - base_sim.boss_ttk);
    let mana_pct = round1(cand_sim.mana_uptime * 100.0);
    let d_mana = if has_real_mana {
        round1((cand_sim.mana_uptime - base_sim.mana_uptime) * 100.0)
    } else {
        0.0
    };
    // A timeout is not a kill. Compare times only when both sides recorded kills.
    let boss_ttk_valid = base_sim.boss_kill_rate > 0.0 && cand_sim.boss_kill_rate > 0.0;

    let mut warnings = Vec::new();
    if has_real_mana && (d_mana <= -6.0 || (mana_pct < 82.0 && d_mana <= -2.0)) {
        warnings.push(BuildBreakerWarning {
            severity: if mana_pct < 75.0 || d_mana <= -12.0 { "high" } else { "medium" }.to_string(),
            code: "sim_oom".to_string(),
            label: format!("OOM ({:+.0}% mana)", d_mana),
            detail: format!("Simulated mana uptime drops to {:.0}%.", mana_pct),
        });
    }
    if d_surv <= -5.0 {
        warnings.push(BuildBreakerWarning {
            severity: if d_surv <= -10.0 { "high" } else { "medium" }.to_string(),
            code: "sim_survival".to_string(),
            label: format!("{} Surv {:.0}%", tier_label, d_surv),
            detail: format!("Simulated {} survival drops to {:.0}%.", tier_full, surv_pct),
        });
    }

    Some(CombatSimDeltaView {
        tier_label: tier_label.to_string(),
        tier_full_label: tier_full.to_string(),
        has_real_mana,
        map_survival_pct: surv_pct,
        d_map_survival_pct: d_surv,
        maps_per_hour: mph,
        d_maps_per_hour: d_mph,
        boss_ttk_sec: ttk,
        d_boss_ttk_sec: d_ttk,
        boss_ttk_valid,
        base_maps_per_hour: round1(base_sim.maps_per_hour),
        base_boss_ttk_sec: round1(base_sim.boss_ttk),
        base_boss_kill_pct: round1(base_sim.boss_kill_rate * 100.0),
        boss_kill_pct: round1(cand_sim.boss_kill_rate * 100.0),
        base_mana_uptime_pct: round1(base_sim.mana_uptime * 100.0),
        mana_uptime_pct: mana_pct,
        d_mana_uptime_pct: d_mana,
        d_sim_fitness: round1(cand_sim.sim_fitness - base_sim.sim_fitness),
        warnings,
        elapsed_ms: round2(t0.elapsed().as_secs_f64() * 1000.0),
    })
}

fn build_craft_variant(
    raw_text: &str,
    cand: &ParsedItem,
    profile: &CharacterProfile,
) -> (String, Vec<String>) {
    let mut notes = Vec::new();
    let mut text = raw_text.to_string();
    let is_weapon = cand.weapon_data.is_some();
    let is_armour = cand.armour_data.is_some();

    if (is_weapon || is_armour) && cand.quality < 20 {
        if text.contains("Quality:") {
            let replaced: Vec<String> = text
                .lines()
                .map(|l| {
                    if l.trim_start().starts_with("Quality:") {
                        "Quality: +20% (augmented)".to_string()
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            text = replaced.join("\n");
        } else {
            text = format!("{}\n--------\nQuality: +20% (augmented)", text);
        }
        notes.push("20% Quality".to_string());
    }

    let filled_runes = cand
        .matched_lines
        .iter()
        .filter(|m| m.source == poe2_paste::ModLineSource::Rune)
        .count()
        .max(cand.runes.len());
    let empty_sockets = (cand.socket_count as usize).saturating_sub(filled_runes);
    if empty_sockets > 0 {
        let mut added: Vec<String> = Vec::new();
        if is_weapon {
            let wd = cand.weapon_data.as_ref().unwrap();
            if wd.phys_dps >= wd.ele_dps * 0.65 {
                for _ in 0..empty_sockets {
                    added.push("18% increased Physical Damage (rune)".to_string());
                }
                notes.push(format!("{}x Greater Iron Rune", empty_sockets));
            } else {
                for _ in 0..empty_sockets {
                    added.push("Adds 1 to 20 Lightning Damage (rune)".to_string());
                }
                notes.push(format!("{}x Storm Rune", empty_sockets));
            }
        } else if is_armour {
            let r = &profile.resistances;
            let mut eles = [
                ("Fire", r.fire + r.fire_overcap),
                ("Cold", r.cold + r.cold_overcap),
                ("Lightning", r.lightning + r.lightning_overcap),
            ];
            eles.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            if eles[0].1 < 85.0 {
                let line = format!("+12% to {} Resistance (rune)", eles[0].0);
                for _ in 0..empty_sockets {
                    added.push(line.clone());
                }
                notes.push(format!("{}x {} Res Rune", empty_sockets, eles[0].0));
            } else {
                for _ in 0..empty_sockets {
                    added.push("20% increased Armour, Evasion and Energy Shield (rune)".to_string());
                }
                notes.push(format!("{}x Iron Rune", empty_sockets));
            }
        }
        if !added.is_empty() {
            text.push_str("\n--------\n");
            text.push_str(&added.join("\n"));
        }
    }

    (text, notes)
}

/// Core DAG evaluation of `cand` against `old` for a single character profile (fast, <0.05 ms).
pub fn eval_slot_pair_fast(
    tbl: &TemplateTable,
    cand: &ParsedItem,
    old: Option<&ParsedItem>,
    profile: &CharacterProfile,
    mode: &str,
) -> (f64, f64, f64, bool, StatDeltas, [f64; 4], bool, Vec<String>) {
    let is_attack = profile.stats.is_attack != 0;
    let is_spell = profile.stats.is_spell != 0;
    let mut params = [0.0f64; DAG_PARAM_COUNT];
    params[DagParams::D_DMG_MORE_FACTOR] = 1.0;
    let mut res_deltas = [0.0f64; 4];
    let mut attr_deltas = [0.0f64; 3];
    let mut delta_mods = Vec::new();

    accumulate_item_into_dag(
        tbl,
        cand,
        1.0,
        is_attack,
        is_spell,
        &mut params,
        &mut res_deltas,
        &mut attr_deltas,
        &mut delta_mods,
    );
    if let Some(o) = old {
        accumulate_item_into_dag(
            tbl,
            o,
            -1.0,
            is_attack,
            is_spell,
            &mut params,
            &mut res_deltas,
            &mut attr_deltas,
            &mut delta_mods,
        );
    }

    let min_ele = res_deltas[0].min(res_deltas[1].min(res_deltas[2]));
    if min_ele != 0.0 && params[DagParams::D_ALL_RES] == 0.0 {
        params[DagParams::D_ALL_RES] = min_ele;
    }

    let snap = make_snapshot(tbl, profile);
    let dag = CompiledBuildDag::specialize(&snap);
    let mut dag_out = [[0.0f64; DAG_OUT_COUNT]; 1];
    dag.eval_batch(&[params], &mut dag_out);
    let m = dag_out[0];

    let _armour_dr = poe2_calcs::armour_reduction_f(
        (profile.stats.armour + params[DagParams::D_ARMOUR_FLAT]).max(0.0),
        2500.0,
    );

    let cdelta = CandidateDelta {
        add_mods: delta_mods,
        add_tags: cand.tags.clone(),
        add_var_lists: Vec::new(),
        add_ramps: Vec::new(),
        skip_base_indices: Vec::new(),
        skip_source_ids: Vec::new(),
        touches_keystone: false,
        touches_jewel_socket: false,
        touches_weapon: cand.weapon_data.is_some(),
        touches_skill_grant: false,
        has_unsupported_parse: cand.has_unrecognized()
            || old.map(|o| o.has_unrecognized()).unwrap_or(false),
    };
    let mut scratch = DeltaScratch::default();
    let delta_eval = eval_delta(&snap, &cdelta, &mut scratch);

    // Weapon DPS swap ratio for attack builds
    let mut weapon_swap_active = false;
    let dps_pct = match (is_attack, &cand.weapon_data, old.and_then(|o| o.weapon_data.as_ref())) {
        (true, Some(cw), Some(ow)) if cw.total_dps > 0.0 && ow.total_dps > 0.0 => {
            weapon_swap_active = true;
            ((cw.total_dps / ow.total_dps) * m[0].exp() - 1.0) * 100.0
        }
        _ => (m[0].exp() - 1.0) * 100.0,
    };
    let ehp_pct = (m[1].exp() - 1.0) * 100.0;
    let w = mode_weights(mode);
    let composite = dps_pct * w.dps_w + ehp_pct * w.ehp_w;

    let cand_ex = extract_combat_extras(tbl, cand, is_attack, is_spell);
    let old_ex = old
        .map(|o| extract_combat_extras(tbl, o, is_attack, is_spell))
        .unwrap_or_default();

    let deltas = StatDeltas {
        life: params[DagParams::D_LIFE_FLAT].round(),
        es: params[DagParams::D_ES_FLAT].round(),
        armour: params[DagParams::D_ARMOUR_FLAT].round(),
        evasion: params[DagParams::D_EVASION_FLAT].round(),
        spirit: m[4].round(),
        mana_regen: round1(m[5]),
        fire_res: res_deltas[0].round(),
        cold_res: res_deltas[1].round(),
        lightning_res: res_deltas[2].round(),
        chaos_res: res_deltas[3].round(),
        move_speed: (cand_ex.move_speed_pct - old_ex.move_speed_pct).round(),
    };

    let needs_oracle = cand.has_unrecognized()
        || old.map(|o| o.has_unrecognized()).unwrap_or(false)
        || delta_eval.status == EvalStatus::NeedsOracle;

    let mut exact_reasons = Vec::new();
    if cand.has_unrecognized() {
        exact_reasons.push(format!(
            "{} unrecognized mod(s) excluded from fast estimate",
            cand.unrecognized_lines.len()
        ));
    }
    if cand
        .matched_lines
        .iter()
        .any(|l| l.normalized_key.contains("level of all") && l.normalized_key.contains("skills"))
    {
        exact_reasons.push("+Skill Levels (verify gem scaling in PoB2)".to_string());
    }
    if needs_oracle && exact_reasons.is_empty() {
        exact_reasons.push("Complex modifier interaction; confirm in full PoB2".to_string());
    }

    (
        round2(dps_pct),
        round2(ehp_pct),
        round2(composite),
        weapon_swap_active,
        deltas,
        res_deltas,
        needs_oracle,
        exact_reasons,
    )
}

/// Evaluate Layer 1 (Active Character Upgrade + Craft Potential + Combat Sim) in-process.
pub fn evaluate_active_character(
    tbl: &TemplateTable,
    raw_text: &str,
    cand: &ParsedItem,
    profile: &CharacterProfile,
    mode: &str,
    combat_sim_tier: &str,
    include_combat_sim: bool,
) -> ActiveUpgradeVerdict {
    let resolved_slots = resolve_candidate_slots(tbl, cand, &profile.equipped_slots);
    let known_category = infer_trade_category("", cand);
    if resolved_slots.is_empty() && known_category.is_none() {
        return ActiveUpgradeVerdict {
            build_id: profile.id.clone(),
            build_name: profile.name.clone(),
            matched_slot: String::new(),
            old_item_name: String::new(),
            old_item_base: String::new(),
            dps_pct: 0.0,
            ehp_pct: 0.0,
            composite_pct: 0.0,
            weapon_swap_active: false,
            deltas: StatDeltas::default(),
            build_breakers: Vec::new(),
            craft_potential: None,
            combat_sim: None,
            needs_exact_pob: false,
            exact_reasons: Vec::new(),
        };
    }

    let slots_to_test: Vec<Option<(&EquippedSlot, ParsedItem)>> = if resolved_slots.is_empty() {
        vec![None]
    } else {
        resolved_slots.into_iter().map(Some).collect()
    };

    let mut best: Option<(
        f64,
        String,
        String,
        String,
        Option<ParsedItem>,
        f64,
        f64,
        f64,
        bool,
        StatDeltas,
        Vec<BuildBreakerWarning>,
        bool,
        Vec<String>,
    )> = None;

    for eq_opt in slots_to_test {
        let (slot_name, old_name, old_base, old_parsed) = match eq_opt {
            Some((eq, parsed)) => (
                eq.slot.clone(),
                eq.name.clone(),
                eq.base.clone(),
                Some(parsed),
            ),
            None => (String::new(), String::new(), String::new(), None),
        };
        let (dps_pct, ehp_pct, composite, w_swap, deltas, res_d, needs_oracle, reasons) =
            eval_slot_pair_fast(tbl, cand, old_parsed.as_ref(), profile, mode);
        let breakers = detect_breakers(
            tbl,
            cand,
            old_parsed.as_ref(),
            res_d,
            deltas.spirit,
            profile,
            None,
        );
        let penalty: f64 = breakers
            .iter()
            .map(|w| if w.severity == "high" { 3.5 } else { 1.0 })
            .sum();
        let rank_score = composite - penalty;

        if best.as_ref().map(|b| rank_score > b.0).unwrap_or(true) {
            best = Some((
                rank_score,
                slot_name,
                old_name,
                old_base,
                old_parsed,
                dps_pct,
                ehp_pct,
                composite,
                w_swap,
                deltas,
                breakers,
                needs_oracle,
                reasons,
            ));
        }
    }

    let (
        _,
        matched_slot,
        old_item_name,
        old_item_base,
        old_parsed,
        dps_pct,
        ehp_pct,
        composite_pct,
        weapon_swap_active,
        deltas,
        build_breakers,
        needs_exact_pob,
        exact_reasons,
    ) = best.unwrap();

    // Craft / socket / quality / open-affix potential
    let mut craft_potential = None;
    if !cand.corrupted && !cand.mirrored && !cand.unidentified {
        let mut open_notes = Vec::new();
        if let Some(op) = cand.open_prefixes {
            if op > 0 {
                open_notes.push(format!(
                    "{} open prefix{}",
                    op,
                    if op > 1 { "es" } else { "" }
                ));
            }
        }
        if let Some(os) = cand.open_suffixes {
            if os > 0 {
                open_notes.push(format!(
                    "{} open suffix{}",
                    os,
                    if os > 1 { "es" } else { "" }
                ));
            }
        }
        let (crafted_text, mut notes) = build_craft_variant(raw_text, cand, profile);
        if !notes.is_empty() {
            let crafted_parsed = parse_clipboard_item(tbl, &crafted_text);
            let (c_dps, c_ehp, c_comp, _, _, _, _, _) =
                eval_slot_pair_fast(tbl, &crafted_parsed, old_parsed.as_ref(), profile, mode);
            let gain = round2(c_comp - composite_pct);
            let mut item_changes = Vec::new();
            if let (Some(a), Some(b)) = (&cand.armour_data, &crafted_parsed.armour_data) {
                for (stat, diff) in [
                    ("AR", b.armour - a.armour),
                    ("EV", b.evasion - a.evasion),
                    ("ES", b.energy_shield - a.energy_shield),
                ] {
                    if diff.abs() >= 0.5 {
                        item_changes.push(format!("{diff:+.0} {stat}"));
                    }
                }
            }
            if let (Some(a), Some(b)) = (&cand.weapon_data, &crafted_parsed.weapon_data) {
                let diff = b.total_dps - a.total_dps;
                if diff.abs() >= 0.05 {
                    item_changes.push(format!("{diff:+.1} weapon DPS"));
                }
            }
            notes.extend(open_notes);
            craft_potential = Some(CraftPotentialView {
                modeled: true,
                item_changes,
                composite_pct: c_comp,
                dps_pct: c_dps,
                ehp_pct: c_ehp,
                gain_over_current: gain,
                notes,
            });
        } else if !open_notes.is_empty() {
            craft_potential = Some(CraftPotentialView {
                modeled: false,
                item_changes: Vec::new(),
                composite_pct,
                dps_pct,
                ehp_pct,
                gain_over_current: 0.0,
                notes: open_notes,
            });
        }
    }

    // Combat Sim paired delta
    let combat_sim = if include_combat_sim {
        let is_attack = profile.stats.is_attack != 0;
        let is_spell = profile.stats.is_spell != 0;
        let cand_ex = extract_combat_extras(tbl, cand, is_attack, is_spell);
        let old_ex = old_parsed
            .as_ref()
            .map(|o| extract_combat_extras(tbl, o, is_attack, is_spell))
            .unwrap_or_default();
        let aps_ratio = match (
            weapon_swap_active,
            cand.weapon_data.as_ref(),
            old_parsed.as_ref().and_then(|o| o.weapon_data.as_ref()),
        ) {
            (true, Some(cw), Some(ow)) if cw.attack_rate > 0.0 && ow.attack_rate > 0.0 => {
                cw.attack_rate / ow.attack_rate
            }
            _ => 0.0,
        };
        run_paired_combat_sim(
            profile,
            dps_pct,
            &deltas,
            &cand_ex,
            &old_ex,
            aps_ratio,
            mode,
            combat_sim_tier,
            None,
        )
    } else {
        None
    };

    ActiveUpgradeVerdict {
        build_id: profile.id.clone(),
        build_name: profile.name.clone(),
        matched_slot,
        old_item_name,
        old_item_base,
        dps_pct,
        ehp_pct,
        composite_pct,
        weapon_swap_active,
        deltas,
        build_breakers,
        craft_potential,
        combat_sim,
        needs_exact_pob,
        exact_reasons,
    }
}

/// Compare every legal active slot using one common damage metric and build.
pub(crate) fn pob_upgrade(
    tbl: &TemplateTable, cand: &ParsedItem, profile: &CharacterProfile,
    raw: &serde_json::Value, mode: &str, tier: &str,
) -> Option<(ActiveUpgradeVerdict, String)> {
    let b = &raw["base"];
    let key = if b["FullDPS"].as_f64().unwrap_or_default() > 0.0 { "FullDPS" } else { "CombinedDPS" };
    let weights = mode_weights(mode);
    let mut best = None;
    for change in raw["changes"].as_array()? {
        let slot = change["slot"].as_str()?;
        let a = &change["after"];
        let pct = |k: &str| {
            let before = b[k].as_f64()?;
            let after = a[k].as_f64()?;
            let n = 100.0 * (after / before - 1.0);
            (before > 0.0 && after >= 0.0 && n.is_finite()).then_some(n)
        };
        let dps_pct = pct(key)?;
        let ehp_pct = pct("TotalEHP")?;
        let composite_pct = weights.dps_w*dps_pct + weights.ehp_w*ehp_pct;
        let diff = |k: &str| Some(a[k].as_f64()? - b[k].as_f64()?);
        let deltas = StatDeltas {
            life: diff("Life")?, es: diff("EnergyShield")?, armour: diff("Armour")?,
            evasion: diff("Evasion")?, spirit: diff("Spirit")?, mana_regen: diff("ManaRegenRecovery")?,
            fire_res: diff("FireResist")?, cold_res: diff("ColdResist")?,
            lightning_res: diff("LightningResist")?, chaos_res: diff("ChaosResist")?,
            move_speed: 100.0 * diff("EffectiveMovementSpeedMod")?,
        };
        let build_breakers = detect_breakers(tbl,cand,None,
            [deltas.fire_res,deltas.cold_res,deltas.lightning_res,deltas.chaos_res],
            deltas.spirit,profile,Some((b,a)));
        let allowed = !build_breakers.iter().any(|w| w.code.contains("req_"));
        let score = composite_pct - build_breakers.iter().map(|w|
            if w.severity == "high" {3.5} else {1.0}).sum::<f64>();
        let rank = (allowed,score);
        if best.as_ref().is_some_and(|(prev,_,_)| *prev >= rank) {continue;}
        let old = profile.equipped_slots.iter().find(|e| e.slot == slot);
        let verdict = ActiveUpgradeVerdict {
            build_id: profile.id.clone(), build_name: profile.name.clone(), matched_slot: slot.into(),
            old_item_name: old.map_or_else(String::new,|e| e.name.clone()),
            old_item_base: old.map_or_else(String::new,|e| e.base.clone()),
            dps_pct,ehp_pct,composite_pct,weapon_swap_active:false,deltas,build_breakers,
            craft_potential:None, combat_sim:None,needs_exact_pob:false,exact_reasons:vec![]
        };
        best = Some((rank,verdict,a));
    }
    let (_,mut v,a) = best?;
    let empty = ItemCombatExtras::default();
    v.combat_sim = run_paired_combat_sim(profile,0.0,&StatDeltas::default(),&empty,&empty,
        0.0,mode,tier,Some((b,a,key)));
    Some((v,key.into()))
}

#[inline]
pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[inline]
pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
