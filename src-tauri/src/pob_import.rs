//! PoB2 share code / XML importer, local `Path of Building (PoE2)\Builds` folder scanner,
//! and 1-click local slot swap helper.

use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::models::{
    BuildAttributes, BuildCombatStats, BuildResistances, BuildStats, CharacterProfile,
    EquippedSlot, TargetGuide, TargetGuideSlot,
};

const SLOT_ORDER: &[&str] = &[
    "Weapon 1",
    "Weapon 2",
    "Weapon 1 Swap",
    "Weapon 2 Swap",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Ring 3",
    "Belt",
];

fn now_iso_approx() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{}", secs)
}

fn gen_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}_{:x}", prefix, nanos)
}

fn decode_xml_entities(s: &str) -> String {
    let mut out = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&#9;", "\t");
    // Decode remaining numeric decimal entities like &#39;
    while let Some(pos) = out.find("&#") {
        if let Some(semi_rel) = out[pos + 2..].find(';') {
            let num_str = &out[pos + 2..pos + 2 + semi_rel];
            let ch_opt = if let Some(hex) = num_str.strip_prefix('x').or_else(|| num_str.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else {
                num_str.parse::<u32>().ok().and_then(char::from_u32)
            };
            if let Some(ch) = ch_opt {
                let mut rep = String::new();
                rep.push(ch);
                out.replace_range(pos..pos + 2 + semi_rel + 1, &rep);
                continue;
            }
        }
        break;
    }
    out.replace("&amp;", "&")
}

fn parse_xml_attrs(tag_attrs: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = tag_attrs.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < n
            && (bytes[i].is_ascii_alphanumeric()
                || matches!(bytes[i], b'_' | b'-' | b':' | b'.'))
        {
            i += 1;
        }
        if i == key_start {
            i += 1;
            continue;
        }
        let key = &tag_attrs[key_start..i];
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n || (bytes[i] != b'"' && bytes[i] != b'\'') {
            continue;
        }
        let quote = bytes[i];
        i += 1;
        let val_start = i;
        while i < n && bytes[i] != quote {
            i += 1;
        }
        let val = decode_xml_entities(&tag_attrs[val_start..i]);
        if i < n {
            i += 1;
        }
        map.insert(key.to_string(), val);
    }
    map
}

fn find_tag_blocks<'a>(xml: &'a str, tag: &str) -> Vec<(HashMap<String, String>, &'a str)> {
    let open_pat = format!("<{}", tag);
    let close_pat = format!("</{}>", tag);
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open_pat) {
        let start = pos + rel;
        let after_name = start + open_pat.len();
        if after_name >= xml.len() {
            break;
        }
        let next_b = xml.as_bytes()[after_name];
        if !(next_b.is_ascii_whitespace() || next_b == b'>' || next_b == b'/') {
            pos = after_name;
            continue;
        }
        let Some(gt_rel) = xml[after_name..].find('>') else {
            break;
        };
        let gt = after_name + gt_rel;
        let self_closing = xml[after_name..gt].trim_end().ends_with('/');
        let attr_slice = if self_closing {
            xml[after_name..gt].trim_end().trim_end_matches('/')
        } else {
            &xml[after_name..gt]
        };
        let attrs = parse_xml_attrs(attr_slice);
        if self_closing {
            out.push((attrs, ""));
            pos = gt + 1;
        } else if let Some(end_rel) = xml[gt + 1..].find(&close_pat) {
            let body = &xml[gt + 1..gt + 1 + end_rel];
            out.push((attrs, body));
            pos = gt + 1 + end_rel + close_pat.len();
        } else {
            break;
        }
    }
    out
}

fn decode_base64_flexible(raw: &str) -> Result<Vec<u8>, String> {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if let Ok(b) = URL_SAFE_NO_PAD.decode(&compact) {
        return Ok(b);
    }
    if let Ok(b) = URL_SAFE.decode(&compact) {
        return Ok(b);
    }
    let std_str = compact.replace('-', "+").replace('_', "/");
    let padded = match std_str.len() % 4 {
        0 => std_str,
        2 => format!("{}==", std_str),
        3 => format!("{}=", std_str),
        _ => std_str,
    };
    STANDARD
        .decode(&padded)
        .map_err(|e| format!("Invalid base64 PoB2 share code: {}", e))
}

/// Decode a PoB2 share code or raw XML into clean UTF-8 XML text.
pub fn decode_pob_to_xml(raw_input: &str) -> Result<String, String> {
    decode_with_limit(raw_input, u64::MAX)
}

pub(crate) fn decode_with_limit(raw_input: &str, limit: u64) -> Result<String, String> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        return Err("Paste a PoB2 share code, PoB2 XML, or pobb.in link.".to_string());
    }
    if trimmed.starts_with("<?xml") || trimmed.starts_with("<PathOfBuilding") {
        return Ok(trimmed.to_string());
    }
    let bytes = decode_base64_flexible(trimmed)?;

    // Try standard zlib first (PoB2 default), then raw deflate, then gzip
    let mut xml = String::new();
    if ZlibDecoder::new(&bytes[..]).take(limit).read_to_string(&mut xml).is_ok()
        && xml.contains("<PathOfBuilding")
    {
        return Ok(xml);
    }
    xml.clear();
    if DeflateDecoder::new(&bytes[..]).take(limit)
        .read_to_string(&mut xml)
        .is_ok()
        && xml.contains("<PathOfBuilding")
    {
        return Ok(xml);
    }
    xml.clear();
    if GzDecoder::new(&bytes[..]).take(limit).read_to_string(&mut xml).is_ok()
        && xml.contains("<PathOfBuilding")
    {
        return Ok(xml);
    }
    Err("Could not decompress PoB2 share code into valid PathOfBuilding XML.".to_string())
}

pub fn summarize_item_raw(raw_text: &str, slot_name: &str) -> (String, String, String) {
    let lines: Vec<&str> = raw_text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let mut idx = 0;
    if idx < lines.len() && lines[idx].starts_with("Item Class:") {
        idx += 1;
    }
    if idx < lines.len() && lines[idx].starts_with("Rarity:") {
        idx += 1;
    }
    if idx < lines.len() && lines[idx] == "--------" {
        idx += 1;
    }
    let name = lines.get(idx).copied().unwrap_or(slot_name).to_string();
    let next = lines.get(idx + 1).copied().unwrap_or("");
    let is_spec = next.is_empty()
        || next == "--------"
        || next.contains(':')
        || next.starts_with("Requires ");
    let base = if is_spec {
        String::new()
    } else {
        next.strip_prefix("Superior ").unwrap_or(next).to_string()
    };
    let label = if !base.is_empty() && base != name {
        format!("{}: {} ({})", slot_name, name, base)
    } else {
        format!("{}: {}", slot_name, name)
    };
    (name, base, label)
}

// Path of Building 2 TreeData/1_0/tree.json, isQuestReward nodes.
// Choice rewards use the parent node, regardless of the variant selected.
const CAMPAIGN_NODES_1_0: &[(u32, &str)] = &[
    (34570, "winter-wolf"),
    (46213, "gembloom"),
    (17386, "candlemass"),
    (22820, "ancient-vows"),
    (49308, "garukhan"),
    (52660, "venom"),
    (49123, "blackjaw"),
    (14354, "gemrot"),
    (61963, "karui"),
    (64768, "justice"),
    (9654, "navali"),
    (30762, "tawhoa"),
    (61559, "tasalio"),
    (7855, "ngamahu"),
    (48343, "vial"),
    (55625, "gemcrust"),
];

fn campaign_rewards(xml: &str) -> Option<Vec<String>> {
    let (tree, body) = find_tag_blocks(xml, "Tree").into_iter().next()?;
    // PoB's activeSpec is one-based. Other specs can be future levelling plans.
    let index = tree
        .get("activeSpec")
        .map_or("1", String::as_str)
        .parse::<usize>()
        .ok()?
        .checked_sub(1)?;
    let (spec, _) = find_tag_blocks(body, "Spec").into_iter().nth(index)?;
    if spec.get("treeVersion")? != "1_0" {
        return None;
    }
    let nodes: HashSet<u32> = spec
        .get("nodes")?
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    Some(
        CAMPAIGN_NODES_1_0
            .iter()
            .filter(|(node, _)| nodes.contains(node))
            .map(|(_, id)| (*id).to_owned())
            .collect(),
    )
}

/// Older saved profiles retain the share code but predate campaign tracking.
pub fn backfill_campaign_rewards(profile: &mut CharacterProfile) {
    if profile.campaign_rewards.is_none() && !profile.pob_code.is_empty() {
        profile.campaign_rewards = decode_pob_to_xml(&profile.pob_code)
            .ok()
            .and_then(|xml| campaign_rewards(&xml));
    }
}

/// Parse a PoB2 XML document or share code into a normalized `CharacterProfile`.
pub fn parse_pob_profile(
    raw_pob_or_xml: &str,
    explicit_name: Option<&str>,
    source: &str,
    source_url: &str,
) -> Result<CharacterProfile, String> {
    let xml = decode_pob_to_xml(raw_pob_or_xml)?;

    let mut ascendancy = String::new();
    let mut class_name = String::new();
    let mut level: u16 = 95;
    let mut main_socket_group: usize = 1;

    if let Some((attrs, _)) = find_tag_blocks(&xml, "Build").into_iter().next() {
        if let Some(a) = attrs.get("ascendClassName") {
            if a != "None" {
                ascendancy = a.clone();
            }
        }
        if let Some(c) = attrs.get("className") {
            class_name = c.clone();
        }
        if let Some(l) = attrs.get("level").and_then(|v| v.parse::<u16>().ok()) {
            level = l;
        }
        if let Some(g) = attrs
            .get("mainSocketGroup")
            .and_then(|v| v.parse::<usize>().ok())
        {
            main_socket_group = g.max(1);
        }
    }

    // Extract main skill from <Skills>
    let mut main_skill = String::new();
    if let Some((_, skills_body)) = find_tag_blocks(&xml, "Skills").into_iter().next() {
        let groups = find_tag_blocks(skills_body, "Skill");
        let chosen = groups
            .get(main_socket_group.saturating_sub(1))
            .or_else(|| groups.first());
        if let Some((s_attrs, s_body)) = chosen {
            if let Some(lbl) = s_attrs.get("label").filter(|s| !s.trim().is_empty()) {
                main_skill = lbl.clone();
            } else {
                for (g_attrs, _) in find_tag_blocks(s_body, "Gem") {
                    if g_attrs.get("enabled").map(|v| v.as_str()) == Some("false") {
                        continue;
                    }
                    if let Some(ns) = g_attrs.get("nameSpec").filter(|s| !s.trim().is_empty()) {
                        main_skill = ns.clone();
                        break;
                    }
                }
            }
        }
    }

    // Extract <PlayerStat stat="..." value="..." />
    let mut pstats: HashMap<String, f64> = HashMap::new();
    for (attrs, _) in find_tag_blocks(&xml, "PlayerStat") {
        if let (Some(k), Some(v)) = (
            attrs.get("stat"),
            attrs.get("value").and_then(|s| s.parse::<f64>().ok()),
        ) {
            if v.is_finite() {
                pstats.insert(k.clone(), v);
            }
        }
    }
    let has_stats = !pstats.is_empty();
    let pget = |keys: &[&str]| -> Option<f64> {
        for k in keys {
            if let Some(&v) = pstats.get(*k) {
                return Some(v);
            }
        }
        None
    };

    // Parse <Item id="...">...</Item>
    let mut items_by_id: HashMap<String, String> = HashMap::new();
    for (attrs, body) in find_tag_blocks(&xml, "Item") {
        if let Some(id) = attrs.get("id").filter(|s| !s.trim().is_empty()) {
            let raw = decode_xml_entities(body).trim().to_string();
            if !raw.is_empty() {
                items_by_id.insert(id.clone(), raw);
            }
        }
    }

    let mut equipped_slots: Vec<EquippedSlot> = Vec::new();
    let mut seen_slots: HashSet<String> = HashSet::new();
    if let Some((items_attrs, items_body)) = find_tag_blocks(&xml, "Items").into_iter().next() {
        let active_set = items_attrs
            .get("activeItemSet")
            .cloned()
            .unwrap_or_else(|| "1".to_string());
        let sets = find_tag_blocks(items_body, "ItemSet");
        let slot_scope = if !sets.is_empty() {
            sets.iter()
                .find(|(a, _)| a.get("id").map(|s| s.as_str()) == Some(active_set.as_str()))
                .or_else(|| sets.first())
                .map(|(_, body)| *body)
                .unwrap_or(items_body)
        } else {
            items_body
        };

        for (sa, _) in find_tag_blocks(slot_scope, "Slot") {
            let slot = sa.get("name").map(|s| s.trim()).unwrap_or("");
            let item_id = sa.get("itemId").map(|s| s.trim()).unwrap_or("");
            if slot.is_empty()
                || item_id.is_empty()
                || item_id == "0"
                || seen_slots.contains(slot)
                || slot.contains("Abyssal Socket")
            {
                continue;
            }
            if let Some(raw) = items_by_id.get(item_id) {
                seen_slots.insert(slot.to_string());
                let (iname, ibase, ilabel) = summarize_item_raw(raw, slot);
                equipped_slots.push(EquippedSlot {
                    slot: slot.to_string(),
                    item_id: item_id.to_string(),
                    name: iname,
                    base: ibase,
                    label: ilabel,
                    raw: raw.clone(),
                });
            }
        }
    }

    equipped_slots.sort_by(|a, b| {
        let ia = SLOT_ORDER.iter().position(|&s| s == a.slot);
        let ib = SLOT_ORDER.iter().position(|&s| s == b.slot);
        match (ia, ib) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.slot.cmp(&b.slot),
        }
    });

    // Infer attack vs spell
    let mut is_attack = 1u8;
    let mut is_spell = 0u8;
    if let Some(w1) = equipped_slots.iter().find(|s| s.slot == "Weapon 1") {
        let wlow = format!("{} {}", w1.base, w1.raw).to_ascii_lowercase();
        if (wlow.contains("wand") || wlow.contains("staff") || wlow.contains("sceptre"))
            && !wlow.contains("quarterstaff")
        {
            is_attack = 0;
            is_spell = 1;
        }
    } else if pget(&["SpellDamage", "CastSpeed"]).is_some() && pget(&["HitChance"]).is_none() {
        is_attack = 0;
        is_spell = 1;
    }

    let total_dps = pget(&["FullDPS", "CombinedDPS", "TotalDPS"])
        .filter(|&v| v > 0.0)
        .unwrap_or(50000.0);

    let stats = BuildStats {
        life: pget(&["Life"]).unwrap_or(2500.0).max(1.0),
        energy_shield: pget(&["EnergyShield"]).unwrap_or(0.0).max(0.0),
        armour: pget(&["Armour"]).unwrap_or(1500.0).max(0.0),
        evasion: pget(&["Evasion"]).unwrap_or(1000.0).max(0.0),
        spirit: pget(&["Spirit"]).unwrap_or(100.0),
        mana_regen: pget(&["ManaRegenRecovery", "ManaRegen"])
            .unwrap_or(35.0)
            .max(0.0),
        total_dps,
        crit_chance: pget(&["CritChance", "PreEffectiveCritChance"]).unwrap_or(20.0),
        crit_multiplier: pget(&["CritMultiplier"]).unwrap_or(2.2).max(1.0),
        base_crit: 7.0,
        fire_res: pget(&["FireResist"]).unwrap_or(75.0),
        cold_res: pget(&["ColdResist"]).unwrap_or(75.0),
        lightning_res: pget(&["LightningResist"]).unwrap_or(75.0),
        chaos_res: pget(&["ChaosResist"]).unwrap_or(0.0),
        is_attack,
        is_spell,
    };

    let attributes = BuildAttributes {
        str: pget(&["Str"]),
        dex: pget(&["Dex"]),
        int: pget(&["Int"]),
        req_str: pget(&["ReqStr"]),
        req_dex: pget(&["ReqDex"]),
        req_int: pget(&["ReqInt"]),
    };

    let resistances = BuildResistances {
        fire: stats.fire_res,
        cold: stats.cold_res,
        lightning: stats.lightning_res,
        chaos: stats.chaos_res,
        fire_overcap: pget(&["FireResistOverCap"]).unwrap_or(0.0),
        cold_overcap: pget(&["ColdResistOverCap"]).unwrap_or(0.0),
        lightning_overcap: pget(&["LightningResistOverCap"]).unwrap_or(0.0),
        chaos_overcap: pget(&["ChaosResistOverCap"]).unwrap_or(0.0),
    };

    let raw_move = pget(&["EffectiveMovementSpeedMod", "MovementSpeedMod"]);
    let move_speed_mod = raw_move.map(|m| if m > 5.0 { m / 100.0 } else { m });
    let mana_max = pget(&["Mana", "ManaUnreserved"]);
    let speed = pget(&["Speed", "CastSpeed", "AttackRate"]);
    let mana_cost = pget(&["ManaCost"]).or_else(|| {
        match (pget(&["ManaCostPerSecond"]), speed) {
            (Some(mcps), Some(sp)) if sp > 0.0 => Some(mcps / sp),
            _ => None,
        }
    });
    let chaos_immune = (stats.life <= 1.5 && stats.energy_shield > 100.0)
        || pget(&["ChaosMaximumHitTaken"]).unwrap_or(0.0) >= 1e8
        || xml.contains("Chaos Inoculation");
    let has_mom = pget(&["MindOverMatter"]).unwrap_or(0.0) > 0.0 || xml.contains("Mind Over Matter");
    let blood_magic = pget(&["BloodMagic"]).unwrap_or(0.0) > 0.0 || xml.contains("Blood Magic");
    let has_real_mana = !blood_magic
        && mana_max.unwrap_or(0.0) > 0.0
        && mana_cost.unwrap_or(0.0) > 0.0
        && speed.unwrap_or(0.0) > 0.0;

    let combat = BuildCombatStats {
        mana: mana_max,
        mana_cost,
        speed,
        move_speed_mod,
        life_regen: pget(&["LifeRegenRecovery", "LifeRegen"]),
        es_recharge: pget(&["EnergyShieldRecharge", "EnergyShieldRechargeRate"]),
        block_chance: pget(&["EffectiveBlockChance", "BlockChance"]),
        spell_block_chance: pget(&["EffectiveSpellBlockChance", "SpellBlockChance"]),
        evade_chance: pget(&["EvadeChance", "MeleeEvadeChance"]),
        deflect_chance: pget(&["DeflectChance"]),
        phys_max_hit: pget(&["PhysicalMaximumHitTaken"]),
        fire_max_hit: pget(&["FireMaximumHitTaken"]),
        cold_max_hit: pget(&["ColdMaximumHitTaken"]),
        lightning_max_hit: pget(&["LightningMaximumHitTaken"]),
        chaos_max_hit: pget(&["ChaosMaximumHitTaken"]),
        spirit_unreserved: pget(&["SpiritUnreserved", "Spirit"]),
        chaos_immune,
        has_mom,
        blood_magic,
        has_real_mana,
    };

    let auto_name = {
        let base_label = if !ascendancy.is_empty() {
            ascendancy.clone()
        } else if !class_name.is_empty() {
            class_name.clone()
        } else {
            "PoE2 Character".to_string()
        };
        if !main_skill.is_empty() {
            format!("{} ({})", base_label, main_skill)
        } else {
            format!("{} Lv {}", base_label, level)
        }
    };
    let name = explicit_name
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or(auto_name);

    let pob_code = if raw_pob_or_xml.trim_start().starts_with('<') {
        if crate::pob_lab::enabled() {
            use std::io::Write;
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(xml.as_bytes()).map_err(|e| e.to_string())?;
            URL_SAFE_NO_PAD.encode(z.finish().map_err(|e| e.to_string())?)
        } else {
            String::new()
        }
    } else {
        raw_pob_or_xml
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    };

    Ok(CharacterProfile {
        id: gen_id("char"),
        name,
        source: source.to_string(),
        source_url: source_url.to_string(),
        updated_at: now_iso_approx(),
        ascendancy,
        class_name,
        level,
        main_skill,
        has_stats,
        pob_code,
        campaign_rewards: campaign_rewards(&xml),
        stats,
        attributes,
        resistances,
        combat,
        equipped_slots,
    })
}

/// Convert a parsed `CharacterProfile` into a 1-stage `TargetGuide` for Layer 2 matching.
pub fn profile_to_target_guide(
    profile: &CharacterProfile,
    table: &poe2_paste::TemplateTable,
) -> TargetGuide {
    let mut gear_slots = Vec::new();
    for eq in &profile.equipped_slots {
        if eq.slot.contains("Flask") || eq.slot.contains("Charm") || eq.slot.contains("Swap") {
            continue;
        }
        let parsed = poe2_paste::parse_clipboard_item(table, &eq.raw);
        let category = crate::evaluator::infer_trade_category(&eq.slot, &parsed).unwrap_or_default();
        gear_slots.push(TargetGuideSlot {
            slot: eq.slot.clone(),
            name: eq.name.clone(),
            base: eq.base.clone(),
            rarity: parsed.rarity.as_str().to_string(),
            category,
            mods: parsed
                .matched_lines
                .iter()
                .take(8)
                .map(|m| m.raw_line.clone())
                .collect(),
        });
    }
    TargetGuide {
        id: format!("guide_{}", profile.id),
        name: format!("{} (Target Guide)", profile.name),
        ascendancy: profile.ascendancy.clone(),
        main_skill: profile.main_skill.clone(),
        target_level: profile.level,
        is_attack: profile.stats.is_attack != 0,
        is_spell: profile.stats.is_spell != 0,
        is_es_heavy: profile.stats.energy_shield > profile.stats.life * 0.45,
        gear_slots,
        early_uniques: Vec::new(),
    }
}

/// 1-click "Equipped" local slot swap: updates the chosen slot on a profile in place and
/// applies approximate stat deltas so consecutive checks immediately reflect the newly equipped item.
pub fn equip_item_locally(
    profile: &mut CharacterProfile,
    slot_name: &str,
    raw_item_text: &str,
    d_life: f64,
    d_es: f64,
    d_armour: f64,
    d_evasion: f64,
    d_spirit: f64,
    d_fire_res: f64,
    d_cold_res: f64,
    d_lightning_res: f64,
    d_chaos_res: f64,
    dps_pct: f64,
) {
    let (name, base, label) = summarize_item_raw(raw_item_text, slot_name);
    if let Some(existing) = profile
        .equipped_slots
        .iter_mut()
        .find(|s| s.slot.eq_ignore_ascii_case(slot_name))
    {
        existing.name = name;
        existing.base = base;
        existing.label = label;
        existing.raw = raw_item_text.to_string();
    } else {
        profile.equipped_slots.push(EquippedSlot {
            slot: slot_name.to_string(),
            item_id: gen_id("slot"),
            name,
            base,
            label,
            raw: raw_item_text.to_string(),
        });
    }

    profile.stats.life = (profile.stats.life + d_life).max(1.0);
    profile.stats.energy_shield = (profile.stats.energy_shield + d_es).max(0.0);
    profile.stats.armour = (profile.stats.armour + d_armour).max(0.0);
    profile.stats.evasion = (profile.stats.evasion + d_evasion).max(0.0);
    profile.stats.spirit += d_spirit;
    profile.stats.total_dps = (profile.stats.total_dps * (1.0 + dps_pct / 100.0)).max(1.0);

    let update_res = |cur: &mut f64, overcap: &mut f64, delta: f64| {
        let total = *cur + *overcap + delta;
        if total >= 75.0 {
            *cur = 75.0;
            *overcap = total - 75.0;
        } else {
            *cur = total;
            *overcap = 0.0;
        }
    };
    update_res(
        &mut profile.resistances.fire,
        &mut profile.resistances.fire_overcap,
        d_fire_res,
    );
    update_res(
        &mut profile.resistances.cold,
        &mut profile.resistances.cold_overcap,
        d_cold_res,
    );
    update_res(
        &mut profile.resistances.lightning,
        &mut profile.resistances.lightning_overcap,
        d_lightning_res,
    );
    update_res(
        &mut profile.resistances.chaos,
        &mut profile.resistances.chaos_overcap,
        d_chaos_res,
    );
    profile.stats.fire_res = profile.resistances.fire;
    profile.stats.cold_res = profile.resistances.cold;
    profile.stats.lightning_res = profile.resistances.lightning;
    profile.stats.chaos_res = profile.resistances.chaos;
    profile.updated_at = now_iso_approx();
}

/// Candidate local `Path of Building (PoE2)\Builds` directories (handles both standard Documents
/// and OneDrive-redirected Documents on Windows).
pub fn candidate_pob2_build_dirs(custom_dir: Option<&str>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(c) = custom_dir.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(c));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let base = PathBuf::from(&profile);
        dirs.push(base.join("Documents").join("Path of Building (PoE2)").join("Builds"));
        dirs.push(
            base.join("OneDrive")
                .join("Documents")
                .join("Path of Building (PoE2)")
                .join("Builds"),
        );
    }
    if let Ok(od) = std::env::var("OneDrive") {
        let p = PathBuf::from(od)
            .join("Documents")
            .join("Path of Building (PoE2)")
            .join("Builds");
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    dirs
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPobBuildFile {
    pub name: String,
    pub path: String,
    pub modified_unix: u64,
}

/// Scan all existing local PoB2 build directories for `.xml` build files (non-recursive + 1 level).
pub fn scan_local_pob2_builds(custom_dir: Option<&str>) -> Vec<LocalPobBuildFile> {
    let mut found = Vec::new();
    let mut seen_paths = HashSet::new();

    fn collect_dir(dir: &Path, depth: u8, out: &mut Vec<LocalPobBuildFile>, seen: &mut HashSet<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() && depth < 2 {
                collect_dir(&path, depth + 1, out, seen);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("xml"))
                .unwrap_or(false)
            {
                let p_str = path.to_string_lossy().to_string();
                if !seen.insert(p_str.clone()) {
                    continue;
                }
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("PoB2 Build")
                    .to_string();
                let modified_unix = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push(LocalPobBuildFile {
                    name,
                    path: p_str,
                    modified_unix,
                });
            }
        }
    }

    for dir in candidate_pob2_build_dirs(custom_dir) {
        if dir.is_dir() {
            collect_dir(&dir, 0, &mut found, &mut seen_paths);
        }
    }
    found.sort_by(|a, b| b.modified_unix.cmp(&a.modified_unix));
    found
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoeNinjaCharacterUrl {
    pub url: String,
    pub character: String,
}

fn simple_percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &s[i + 1..i + 3];
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Recognize and normalize a `poe.ninja` PoE2/PoE1 character URL (both `/profile/` and `/builds/`).
pub fn parse_poeninja_character_url(raw_input: &str) -> Option<PoeNinjaCharacterUrl> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return None;
    }
    let normalized = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else if trimmed.starts_with("poe.ninja/") || trimmed.starts_with("www.poe.ninja/") {
        format!("https://{}", trimmed)
    } else {
        return None;
    };
    let after_scheme = normalized
        .strip_prefix("https://")
        .or_else(|| normalized.strip_prefix("http://"))?;
    let (host, path_and_query) = after_scheme.split_once('/')?;
    let host_low = host.to_ascii_lowercase();
    if host_low != "poe.ninja" && host_low != "www.poe.ninja" {
        return None;
    }
    let path_only = path_and_query.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path_only.split('/').filter(|s| !s.is_empty()).collect();
    let char_idx = parts
        .iter()
        .position(|p| p.eq_ignore_ascii_case("character"))?;
    // /poe2/builds/{league}/character/{account}/{name} vs /poe2/profile/{account}/{league}/character/{name}
    let char_seg = parts
        .get(char_idx + 2)
        .or_else(|| parts.get(char_idx + 1))?;
    let character = simple_percent_decode(char_seg);
    if character.is_empty() {
        return None;
    }
    let clean_url = normalized.split('#').next().unwrap_or(&normalized).to_string();
    Some(PoeNinjaCharacterUrl {
        url: clean_url,
        character,
    })
}

/// Extract a `pobb.in` paste ID if the input is a `pobb.in` link.
pub fn parse_pobbin_id(raw_input: &str) -> Option<String> {
    let trimmed = raw_input.trim();
    let rest = trimmed
        .strip_prefix("https://pobb.in/")
        .or_else(|| trimmed.strip_prefix("http://pobb.in/"))
        .or_else(|| trimmed.strip_prefix("https://www.pobb.in/"))
        .or_else(|| trimmed.strip_prefix("http://www.pobb.in/"))
        .or_else(|| trimmed.strip_prefix("pobb.in/"))?;
    let id = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    if id.len() >= 4
        && id.len() <= 32
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Some(id.to_string())
    } else {
        None
    }
}

/// Parse a chunked WebView2 document-title transfer frame:
/// `PE_POB:<nonce>:<idx>/<total>:<data>`
pub fn parse_poeninja_title_chunk<'a>(
    title: &'a str,
    expected_nonce: &str,
) -> Option<(usize, usize, &'a str)> {
    let prefix = format!("PE_POB:{}:", expected_nonce);
    let rest = title.strip_prefix(&prefix)?;
    let (header, data) = rest.split_once(':')?;
    let (idx_s, total_s) = header.split_once('/')?;
    let idx: usize = idx_s.parse().ok()?;
    let total: usize = total_s.parse().ok()?;
    if total == 0 || total > 128 || idx >= total {
        return None;
    }
    Some((idx, total, data))
}

/// Fetch raw PoB2 code from `pobb.in/<id>/raw`, with fallback to `poeengine.com/api/pobb`.
pub async fn fetch_pobbin_code(id: &str) -> Result<String, String> {
    let clean_id = id.trim();
    if clean_id.len() < 4
        || clean_id.len() > 32
        || !clean_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("Invalid pobb.in ID: {}", clean_id));
    }
    let client = reqwest::Client::builder()
        .user_agent("PoEEngine-Overlay/0.1 (https://poeengine.com)")
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;

    let direct_url = format!("https://pobb.in/{}/raw", clean_id);
    if let Ok(resp) = client.get(&direct_url).send().await {
        if resp.status().is_success() {
            if let Ok(body) = resp.text().await {
                let t = body.trim();
                if t.len() >= 40 && !t.starts_with("<html") && !t.starts_with("<!DOCTYPE") {
                    return Ok(t.to_string());
                }
            }
        }
    }

    let fallback_url = format!("https://poeengine.com/api/pobb?id={}", clean_id);
    let resp = client
        .get(&fallback_url)
        .send()
        .await
        .map_err(|e| format!("Could not fetch pobb.in/{}: {}", clean_id, e))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Could not fetch pobb.in/{} (HTTP {}).",
            clean_id,
            resp.status()
        ));
    }
    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    if let Some(code) = json.get("code").and_then(|v| v.as_str()) {
        let t = code.trim();
        if !t.is_empty() {
            return Ok(t.to_string());
        }
    }
    Err(format!("pobb.in/{} did not return a PoB2 code.", clean_id))
}

/// Extract an embedded pobb.in ID or raw PoB2 share code from poe.ninja character HTML.
pub fn extract_pob_from_poeninja_html(html: &str) -> Option<(String, bool)> {
    // 1. Embedded pobb.in link
    if let Some(idx) = html.find("pobb.in/") {
        let rest = &html[idx + 8..];
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if id.len() >= 4 && id.len() <= 32 {
            return Some((id, true));
        }
    }
    // 2. Embedded JSON field `"pobCode":"..."` or `"pathOfBuildingCode":"..."`
    for key in ["\"pobCode\"", "\"pathOfBuildingCode\"", "\"exportCode\""] {
        if let Some(pos) = html.find(key) {
            let after = &html[pos + key.len()..];
            if let Some(colon) = after.find(':') {
                let rest = after[colon + 1..].trim_start();
                if let Some(stripped) = rest.strip_prefix('"') {
                    if let Some(end_q) = stripped.find('"') {
                        let code = &stripped[..end_q];
                        if code.len() >= 80 {
                            return Some((code.to_string(), false));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Fetch a `pobb.in/<id>` link asynchronously, or pass through raw PoB2 code/XML.
pub async fn fetch_pobbin_or_passthrough(raw_input: &str) -> Result<(String, String, String), String> {
    let trimmed = raw_input.trim();
    if let Some(id) = parse_pobbin_id(trimmed) {
        let code = fetch_pobbin_code(&id).await?;
        return Ok((code, "pobb.in".to_string(), format!("https://pobb.in/{}", id)));
    }
    Ok((trimmed.to_string(), "pob".to_string(), String::new()))
}

#[cfg(test)]
mod campaign_tests {
    use super::*;

    #[test]
    fn only_allocated_rewards_on_the_active_tree_count() {
        let xml = r#"<PathOfBuilding2>
            <Build level="95"><PlayerStat stat="Spirit" value="100"/></Build>
            <Tree activeSpec="2">
                <Spec treeVersion="1_0" nodes="55625,48343"/>
                <Spec treeVersion="1_0" nodes="1,34570, 22820,22820,146213">
                    <Override nodeId="52660"/>
                </Spec>
            </Tree>
        </PathOfBuilding2>"#;
        let profile = parse_pob_profile(xml, None, "pob_file", "").unwrap();
        assert_eq!(profile.campaign_rewards.unwrap(), ["winter-wolf", "ancient-vows"]);
        assert!(campaign_rewards(&xml.replace("1_0", "0_5")).is_none());
        assert!(campaign_rewards(&xml.replace("activeSpec=\"2\"", "activeSpec=\"3\"")).is_none());
        assert!(campaign_rewards("<Build level=\"99\"/>").is_none());
    }

    #[test]
    fn saved_share_codes_recover_rewards_without_reimporting() {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let xml = br#"<PathOfBuilding2><Tree><Spec treeVersion="1_0" nodes="17386,34570,46213"/></Tree></PathOfBuilding2>"#;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(xml).unwrap();
        let code = URL_SAFE_NO_PAD.encode(encoder.finish().unwrap());
        let profile = parse_pob_profile(&code, None, "poe.ninja", "").unwrap();
        let mut saved = serde_json::to_value(&profile).unwrap();
        saved.as_object_mut().unwrap().remove("campaignRewards");
        let mut old: CharacterProfile = serde_json::from_value(saved).unwrap();
        backfill_campaign_rewards(&mut old);
        assert_eq!(old.campaign_rewards, profile.campaign_rewards);
        assert_eq!(old.campaign_rewards.unwrap(), ["winter-wolf", "gembloom", "candlemass"]);
    }

    #[test]
    fn reward_nodes_map_to_distinct_checklist_entries() {
        let catalog: serde_json::Value = serde_json::from_str(include_str!("../../ui/campaign.json")).unwrap();
        let mut nodes = HashSet::new();
        let mut ids = HashSet::new();
        for &(node, id) in CAMPAIGN_NODES_1_0 {
            assert!(nodes.insert(node) && ids.insert(id));
            assert!(catalog["objectives"].as_array().unwrap().iter().any(|o| o["id"] == id));
        }
    }
}

/// Test-only starter profile for Rust unit tests (never shown in the live app UI).
#[cfg(test)]
pub fn sample_starter_profile() -> CharacterProfile {
    CharacterProfile {
        id: "sample_deadeye_bow".to_string(),
        name: "Sample: Deadeye Ice Shot (Lv 88)".to_string(),
        source: "sample".to_string(),
        source_url: String::new(),
        updated_at: now_iso_approx(),
        ascendancy: "Deadeye".to_string(),
        class_name: "Ranger".to_string(),
        level: 88,
        main_skill: "Ice Shot".to_string(),
        has_stats: true,
        pob_code: String::new(),
        campaign_rewards: None,
        stats: BuildStats {
            life: 2450.0,
            energy_shield: 420.0,
            armour: 1200.0,
            evasion: 6800.0,
            spirit: 100.0,
            mana_regen: 48.0,
            total_dps: 145000.0,
            crit_chance: 32.0,
            crit_multiplier: 3.1,
            base_crit: 7.0,
            fire_res: 75.0,
            cold_res: 75.0,
            lightning_res: 75.0,
            chaos_res: 18.0,
            is_attack: 1,
            is_spell: 0,
        },
        attributes: BuildAttributes {
            str: Some(92.0),
            dex: Some(230.0),
            int: Some(85.0),
            req_str: Some(80.0),
            req_dex: Some(180.0),
            req_int: Some(72.0),
        },
        resistances: BuildResistances {
            fire: 75.0,
            cold: 75.0,
            lightning: 75.0,
            chaos: 18.0,
            fire_overcap: 14.0,
            cold_overcap: 20.0,
            lightning_overcap: 10.0,
            chaos_overcap: 0.0,
        },
        combat: BuildCombatStats {
            mana: Some(620.0),
            mana_cost: Some(26.0),
            speed: Some(3.1),
            move_speed_mod: Some(1.25),
            life_regen: Some(65.0),
            es_recharge: Some(110.0),
            block_chance: Some(0.0),
            spell_block_chance: Some(0.0),
            evade_chance: None,
            deflect_chance: Some(15.0),
            phys_max_hit: None,
            fire_max_hit: None,
            cold_max_hit: None,
            lightning_max_hit: None,
            chaos_max_hit: None,
            spirit_unreserved: Some(18.0),
            chaos_immune: false,
            has_mom: false,
            blood_magic: false,
            has_real_mana: true,
        },
        equipped_slots: vec![
            EquippedSlot {
                slot: "Weapon 1".to_string(),
                item_id: "1".to_string(),
                name: "Gale Strike".to_string(),
                base: "Zealot Bow".to_string(),
                label: "Weapon 1: Gale Strike (Zealot Bow)".to_string(),
                raw: "Item Class: Bows\nRarity: Rare\nGale Strike\nZealot Bow\n--------\nQuality: +20% (augmented)\nSockets: S S\n--------\nItem Level: 78\n--------\n78% increased Physical Damage\nAdds 12 to 24 Physical Damage\n14% increased Attack Speed\n".to_string(),
            },
            EquippedSlot {
                slot: "Ring 1".to_string(),
                item_id: "2".to_string(),
                name: "Bramble Coil".to_string(),
                base: "Ruby Ring".to_string(),
                label: "Ring 1: Bramble Coil (Ruby Ring)".to_string(),
                raw: "Item Class: Rings\nRarity: Rare\nBramble Coil\nRuby Ring\n--------\nItem Level: 74\n--------\n+24% to Fire Resistance (implicit)\n--------\n+48 to maximum Life\n+22% to Cold Resistance\n+18 to Dexterity\n".to_string(),
            },
            EquippedSlot {
                slot: "Ring 2".to_string(),
                item_id: "3".to_string(),
                name: "Rift Loop".to_string(),
                base: "Amethyst Ring".to_string(),
                label: "Ring 2: Rift Loop (Amethyst Ring)".to_string(),
                raw: "Item Class: Rings\nRarity: Rare\nRift Loop\nAmethyst Ring\n--------\nItem Level: 76\n--------\n+11% to Chaos Resistance (implicit)\n--------\n+54 to maximum Life\n+30% to Lightning Resistance\nAdds 6 to 12 Cold Damage to Attacks\n".to_string(),
            },
            EquippedSlot {
                slot: "Boots".to_string(),
                item_id: "4".to_string(),
                name: "Wind Treads".to_string(),
                base: "Lizardscale Boots".to_string(),
                label: "Boots: Wind Treads (Lizardscale Boots)".to_string(),
                raw: "Item Class: Boots\nRarity: Rare\nWind Treads\nLizardscale Boots\n--------\nItem Level: 75\n--------\n20% increased Movement Speed\n+55 to maximum Life\n+28% to Fire Resistance\n".to_string(),
            },
            EquippedSlot {
                slot: "Body Armour".to_string(),
                item_id: "5".to_string(),
                name: "Shadow Hide".to_string(),
                base: "Waxed Jacket".to_string(),
                label: "Body Armour: Shadow Hide (Waxed Jacket)".to_string(),
                raw: "Item Class: Body Armours\nRarity: Rare\nShadow Hide\nWaxed Jacket\n--------\nQuality: +20% (augmented)\n--------\nItem Level: 78\n--------\n85% increased Evasion and Energy Shield\n+75 to maximum Life\n+32% to Cold Resistance\n".to_string(),
            },
        ],
    }
}
