//! Layer 4: Non-OAuth Price Check.
//! - Local cached `poe.ninja` / `poe2scout` economy prices (with disk persistence + TTL).
//! - Instant 1-click Trade2 B64Gzip search URL auto-selecting top matched meta/high-tier mods
//!   (verified official PoE2 `/api/trade2/data/stats` IDs matching `PoEEngine-Trade`).
//! - On-demand rate-limit-compliant `pathofexile.com/api/trade2/search` + `/fetch` live pricing.

use std::collections::HashMap;
use std::io::Write;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use poe2_moddb::ModType;
use poe2_paste::{ItemRarity, ParsedItem, TemplateTable};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::evaluator::infer_trade_category;
use crate::models::{MetaCatalog, MetaValueVerdict, PriceCheckVerdict, TradeModFilterPreview};

pub const TRADE2_SEARCH_BASE_URL: &str = "https://www.pathofexile.com/trade2/search/poe2";
pub const TRADE2_API_BASE: &str = "https://www.pathofexile.com/api/trade2";

/// Verified official PoE2 Trade2 stat IDs (matching `PoEEngine-Trade` and `trade_links.py`).
pub fn stat_id_for_meta_key(key: &str) -> Option<(&'static str, &'static str)> {
    match key {
        "life" => Some(("pseudo.pseudo_total_life", "Total Life")),
        "es" => Some(("pseudo.pseudo_total_energy_shield", "Total Energy Shield")),
        "ele_res" => Some(("pseudo.pseudo_total_elemental_resistance", "Total Ele Res")),
        "chaos_res" => Some(("pseudo.pseudo_total_chaos_resistance", "Total Chaos Res")),
        "all_attrs" => Some(("pseudo.pseudo_total_attributes", "Total Attributes")),
        "move_speed" => Some(("explicit.stat_2250533757", "Movement Speed %")),
        "spirit" => Some(("explicit.stat_2704225257", "Spirit")),
        "attack_speed" => Some(("explicit.stat_681332047", "Attack Speed %")),
        "cast_speed" => Some(("explicit.stat_2891184298", "Cast Speed %")),
        "spell_damage" => Some(("explicit.stat_2974417149", "Spell Damage %")),
        "chaos_damage" => Some(("explicit.stat_736967255", "Chaos Damage %")),
        "lightning_damage" => Some(("explicit.stat_2231156303", "Lightning Damage %")),
        "cold_damage" => Some(("explicit.stat_3291658075", "Cold Damage %")),
        "fire_damage" => Some(("explicit.stat_3962278098", "Fire Damage %")),
        "phys_damage" => Some(("explicit.stat_1509134228", "Physical Damage %")),
        "crit_chance" => Some(("explicit.stat_587431675", "Crit Hit Chance %")),
        "crit_damage" => Some(("explicit.stat_3556824919", "Crit Damage Bonus %")),
        "mana_regen" => Some(("explicit.stat_789117908", "Mana Regen %")),
        "lvl_spell" => Some(("explicit.stat_124131830", "+Level of Spell Skills")),
        "lvl_projectile" => Some(("explicit.stat_1202301673", "+Level of Projectile Skills")),
        "lvl_melee" => Some(("explicit.stat_9187492", "+Level of Melee Skills")),
        "lvl_minion" => Some(("explicit.stat_2162097452", "+Level of Minion Skills")),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EconomyPriceEntry {
    pub name: String,
    pub source: String,
    pub chaos_value: f64,
    pub divine_value: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EconomyCache {
    pub league: String,
    pub updated_unix: u64,
    pub ex_per_divine: f64,
    pub chaos_per_divine: f64,
    /// Lowercase unique/item name -> cached price entry.
    pub prices: HashMap<String, EconomyPriceEntry>,
}

impl EconomyCache {
    pub fn lookup_name(&self, name: &str) -> Option<&EconomyPriceEntry> {
        let key = name
            .trim()
            .strip_prefix("Foulborn ")
            .unwrap_or(name.trim())
            .to_ascii_lowercase();
        self.prices.get(&key)
    }

    pub fn is_fresh(&self, ttl_secs: u64) -> bool {
        if self.updated_unix == 0 || self.prices.is_empty() {
            return false;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        now.saturating_sub(self.updated_unix) < ttl_secs
    }
}

/// Percent-encode a league path segment for Trade2 URLs.
fn encode_path_segment(s: &str) -> String {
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

/// Encode a Trade2 query JSON object into PoE2's native B64Gzip slug (identical to `PoEEngine-Trade`).
pub fn encode_trade2_query_slug(query_obj: &Value) -> Result<String, String> {
    let raw = serde_json::to_vec(query_obj).map_err(|e| e.to_string())?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&raw).map_err(|e| e.to_string())?;
    let gz = enc.finish().map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(&gz))
}

/// Extract numeric value for a meta key from a parsed item so Trade2 queries set sensible `min` floors.
fn item_stat_value_for_key(tbl: &TemplateTable, item: &ParsedItem, key: &str) -> f64 {
    let sum_base = |names: &[&str]| -> f64 {
        item.mods
            .iter()
            .filter(|m| m.kind() == ModType::Base && names.contains(&tbl.stat_name(m.stat_id)))
            .map(|m| m.value)
            .sum()
    };
    let sum_inc = |names: &[&str]| -> f64 {
        item.mods
            .iter()
            .filter(|m| m.kind() == ModType::Inc && names.contains(&tbl.stat_name(m.stat_id)))
            .map(|m| m.value)
            .sum()
    };

    match key {
        "life" => sum_base(&["Life"]) + sum_base(&["Str", "AllAttributes"]) * 2.0,
        "es" => {
            item.armour_data
                .as_ref()
                .map(|a| a.energy_shield)
                .unwrap_or(0.0)
                + sum_base(&["EnergyShield"])
        }
        "ele_res" => {
            sum_base(&["FireResist", "ColdResist", "LightningResist"])
                + sum_base(&["ElementalResist"]) * 3.0
        }
        "chaos_res" => sum_base(&["ChaosResist"]),
        "all_attrs" => {
            sum_base(&["Str", "Dex", "Int"]) + sum_base(&["AllAttributes"]) * 3.0
        }
        "move_speed" => {
            item.mods
                .iter()
                .filter(|m| tbl.stat_name(m.stat_id) == "MovementSpeed")
                .map(|m| m.value)
                .sum()
        }
        "spirit" => item.spirit.unwrap_or(0) as f64 + sum_base(&["Spirit"]),
        "attack_speed" => {
            item.weapon_data
                .as_ref()
                .map(|w| w.attack_speed_inc)
                .unwrap_or(0.0)
                + item
                    .mods
                    .iter()
                    .filter(|m| {
                        tbl.stat_name(m.stat_id) == "Speed"
                            && m.kind() == ModType::Inc
                            && (m.flags == 0 || (m.flags & 1) != 0)
                    })
                    .map(|m| m.value)
                    .sum::<f64>()
        }
        "cast_speed" => item
            .mods
            .iter()
            .filter(|m| {
                tbl.stat_name(m.stat_id) == "Speed"
                    && m.kind() == ModType::Inc
                    && ((m.flags & 2) != 0 || (m.flags & 16) != 0)
            })
            .map(|m| m.value)
            .sum(),
        "spell_damage" => sum_inc(&["SpellDamage"]),
        "chaos_damage" => sum_inc(&["ChaosDamage"]),
        "lightning_damage" => sum_inc(&["LightningDamage"]),
        "cold_damage" => sum_inc(&["ColdDamage"]),
        "fire_damage" => sum_inc(&["FireDamage"]),
        "phys_damage" => sum_inc(&["PhysicalDamage"]),
        "crit_chance" => sum_inc(&["CritChance"]),
        "crit_damage" => sum_base(&["CritMultiplier"]),
        "mana_regen" => sum_inc(&["ManaRegen", "ManaRecoveryRate", "ManaRegenRecovery"]),
        "lvl_spell" | "lvl_projectile" | "lvl_melee" | "lvl_minion" => {
            for ml in &item.matched_lines {
                if ml.normalized_key.contains("level of all") {
                    if let Some(rr) = ml.roll_ranges.first() {
                        return rr.value;
                    }
                    // Extract first digit from raw_line
                    for tok in ml.raw_line.split_whitespace() {
                        let clean = tok.trim_start_matches('+');
                        if let Ok(v) = clean.parse::<f64>() {
                            return v;
                        }
                    }
                }
            }
            0.0
        }
        _ => 0.0,
    }
}

/// Build an official PoE2 Trade2 search JSON query + B64Gzip browser URL auto-selecting
/// the item's top matched meta mods with `roll_buffer` (default `0.85`).
pub fn build_trade2_price_query(
    tbl: &TemplateTable,
    item: &ParsedItem,
    meta: &MetaValueVerdict,
    league: &str,
    roll_buffer: f64,
) -> (Value, String, String, Vec<TradeModFilterPreview>) {
    let clean_league = if league.trim().is_empty() {
        "Standard"
    } else {
        league.trim()
    };
    let buf = roll_buffer.clamp(0.5, 1.0);

    // Unique item: exact unique name search
    if matches!(item.rarity, ItemRarity::Unique | ItemRarity::Relic) && !item.name.is_empty() {
        let uname = item
            .name
            .trim()
            .strip_prefix("Foulborn ")
            .unwrap_or(item.name.trim());
        let query = json!({
            "status": { "option": "available" },
            "name": uname,
            "filters": {},
            "stats": [{ "type": "and", "filters": [] }]
        });
        let slug = encode_trade2_query_slug(&query).unwrap_or_default();
        let url = format!(
            "{}/{}/{}",
            TRADE2_SEARCH_BASE_URL,
            encode_path_segment(clean_league),
            slug
        );
        return (
            query,
            url,
            format!("Unique: {}", uname),
            Vec::new(),
        );
    }

    let category = infer_trade_category("", item);
    let mut filters = serde_json::Map::new();
    if let Some(ref cat) = category {
        filters.insert(
            "type_filters".to_string(),
            json!({
                "filters": {
                    "category": { "option": cat },
                    "rarity": { "option": "nonunique" }
                }
            }),
        );
    }

    let mut equip_filters = serde_json::Map::new();
    let mut summary_parts = Vec::new();
    if let Some(ref cat) = category {
        summary_parts.push(cat.clone());
    }

    if let Some(ref wd) = item.weapon_data {
        // Levelling attack weapons also need a meaningful damage floor.
        let attack_weapon = matches!(category.as_deref(), Some(
            "weapon.twomace" | "weapon.onemace" | "weapon.bow" | "weapon.crossbow"
            | "weapon.quarterstaff" | "weapon.spear" | "weapon.claw" | "weapon.dagger"
        ));
        if wd.total_dps >= 150.0 || (attack_weapon && wd.total_dps * buf >= 1.0) {
            let min_dps = (wd.total_dps * buf).floor();
            equip_filters.insert("dps".to_string(), json!({ "min": min_dps }));
            summary_parts.push(format!(">={} DPS", min_dps as i64));
        }
    }
    if let Some(ref ad) = item.armour_data {
        if ad.energy_shield >= 150.0 {
            let min_es = (ad.energy_shield * buf).floor();
            equip_filters.insert("es".to_string(), json!({ "min": min_es }));
            summary_parts.push(format!(">={} ES", min_es as i64));
        }
    }
    if !equip_filters.is_empty() {
        filters.insert(
            "equipment_filters".to_string(),
            json!({ "disabled": false, "filters": equip_filters }),
        );
    }

    // Auto-pick top matched meta keys (plus universal fallback order if item wasn't high meta)
    let mut candidate_keys: Vec<String> = meta.top_trade_stat_keys.clone();
    for fallback in [
        "lvl_spell",
        "lvl_minion",
        "lvl_projectile",
        "lvl_melee",
        "move_speed",
        "spirit",
        "life",
        "es",
        "ele_res",
        "chaos_res",
        "attack_speed",
        "cast_speed",
        "crit_damage",
        "spell_damage",
    ] {
        if !candidate_keys.iter().any(|k| k == fallback) {
            candidate_keys.push(fallback.to_string());
        }
    }

    let mut stat_filters = Vec::new();
    let mut previews = Vec::new();

    for key in candidate_keys {
        if previews.len() >= 4 {
            break;
        }
        let Some((stat_id, label)) = stat_id_for_meta_key(&key) else {
            continue;
        };
        let raw_val = item_stat_value_for_key(tbl, item, &key);
        let min_threshold = if key.starts_with("lvl_") { 1.0 } else { 10.0 };
        if raw_val < min_threshold {
            continue;
        }
        let min_val = if key.starts_with("lvl_") {
            raw_val.floor()
        } else {
            (raw_val * buf).floor().max(1.0)
        };
        stat_filters.push(json!({
            "id": stat_id,
            "value": { "min": min_val }
        }));
        summary_parts.push(format!("{}>={}", label, min_val as i64));
        previews.push(TradeModFilterPreview {
            stat_id: stat_id.to_string(),
            label: label.to_string(),
            raw_value: raw_val.round(),
            min_value: min_val,
            enabled: true,
        });
    }

    let query = json!({
        "status": { "option": "available" },
        "filters": Value::Object(filters),
        "stats": [{
            "type": "and",
            "filters": stat_filters
        }]
    });

    let slug = encode_trade2_query_slug(&query).unwrap_or_default();
    let url = format!(
        "{}/{}/{}",
        TRADE2_SEARCH_BASE_URL,
        encode_path_segment(clean_league),
        slug
    );
    let summary = if summary_parts.is_empty() {
        format!("Trade2: {}", item.base_name)
    } else {
        summary_parts.join(" | ")
    };

    (query, url, summary, previews)
}

/// Offline Layer 4 summary built in <0.1 ms (cached economy lookup + instant B64Gzip Trade2 URL).
pub fn build_offline_price_verdict(
    tbl: &TemplateTable,
    item: &ParsedItem,
    meta: &MetaValueVerdict,
    econ_cache: &EconomyCache,
    meta_catalog: &MetaCatalog,
    league: &str,
    roll_buffer: f64,
) -> PriceCheckVerdict {
    let (_query, trade2_url, trade2_summary, auto_selected_filters) =
        build_trade2_price_query(tbl, item, meta, league, roll_buffer);

    let mut cached_source = None;
    let mut cached_chaos = None;
    let mut cached_divines = None;
    let mut cached_label = None;

    if matches!(item.rarity, ItemRarity::Unique | ItemRarity::Relic) && !item.name.is_empty() {
        if let Some(hit) = econ_cache.lookup_name(&item.name) {
            cached_source = Some(hit.source.clone());
            cached_chaos = Some(hit.chaos_value);
            cached_divines = Some(hit.divine_value);
            cached_label = Some(format_div_or_chaos(hit.divine_value, hit.chaos_value));
        } else {
            let cname = item
                .name
                .trim()
                .strip_prefix("Foulborn ")
                .unwrap_or(item.name.trim())
                .to_ascii_lowercase();
            if let Some(mu) = meta_catalog
                .meta_uniques
                .iter()
                .find(|u| u.name.to_ascii_lowercase() == cname && u.est_divines > 0.0)
            {
                cached_source = Some("meta_catalog".to_string());
                cached_divines = Some(mu.est_divines);
                cached_label = Some(format!("~{:.1} Div (ref)", mu.est_divines));
            }
        }
    }

    PriceCheckVerdict {
        cached_source,
        cached_chaos,
        cached_divines,
        cached_label,
        trade2_url,
        trade2_summary,
        auto_selected_filters,
        live_listing_count: None,
        live_median_label: None,
        live_min_label: None,
        live_sample_prices: Vec::new(),
        live_status: "ready".to_string(),
        live_error: None,
    }
}

fn format_div_or_chaos(div: f64, chaos: f64) -> String {
    if div >= 0.8 {
        format!("{:.1} Div", div)
    } else if chaos >= 1.0 {
        format!("{:.0} Chaos", chaos)
    } else if div > 0.0 {
        format!("{:.2} Div", div)
    } else {
        "Low".to_string()
    }
}

/// Simple rate-limit tracker respecting GGG's `X-Rate-Limit-*-State` and `Retry-After` headers.
#[derive(Default)]
pub struct TradeRateLimiter {
    pub blocked_until: Option<Instant>,
    pub last_request: Option<Instant>,
}

impl TradeRateLimiter {
    pub fn check_ready(&self) -> Result<(), u64> {
        let now = Instant::now();
        if let Some(until) = self.blocked_until {
            if until > now {
                return Err((until - now).as_secs().max(1));
            }
        }
        if let Some(last) = self.last_request {
            let min_gap = Duration::from_millis(1200);
            if now.duration_since(last) < min_gap {
                return Err(1);
            }
        }
        Ok(())
    }

    pub fn record_response(&mut self, retry_after_secs: Option<u64>, near_limit: bool) {
        let now = Instant::now();
        self.last_request = Some(now);
        if let Some(ra) = retry_after_secs {
            self.blocked_until = Some(now + Duration::from_secs(ra.max(2)));
        } else if near_limit {
            self.blocked_until = Some(now + Duration::from_secs(4));
        }
    }
}

fn parse_near_rate_limit(headers: &reqwest::header::HeaderMap) -> bool {
    let state = headers
        .get("x-rate-limit-ip-state")
        .and_then(|v| v.to_str().ok());
    let rule = headers.get("x-rate-limit-ip").and_then(|v| v.to_str().ok());
    let (Some(st), Some(rl)) = (state, rule) else {
        return false;
    };
    for (s_seg, r_seg) in st.split(',').zip(rl.split(',')) {
        let cur: u32 = s_seg
            .split(':')
            .next()
            .and_then(|x| x.parse().ok())
            .unwrap_or(0);
        let max: u32 = r_seg
            .split(':')
            .next()
            .and_then(|x| x.parse().ok())
            .unwrap_or(100);
        if max > 0 && cur + 1 >= max {
            return true;
        }
    }
    false
}

/// On-demand non-OAuth live price check against `pathofexile.com/api/trade2/search` + `/fetch`.
/// Runs ONLY when the user explicitly clicks "Price Check".
pub async fn run_live_trade2_price_check(
    query: Value,
    league: &str,
    ex_per_div: f64,
    chaos_per_div: f64,
    limiter: &tokio::sync::Mutex<TradeRateLimiter>,
) -> Result<(u32, String, String, Vec<String>), String> {
    {
        let guard = limiter.lock().await;
        if let Err(wait_s) = guard.check_ready() {
            return Err(format!("Rate limit cooldown: retry in {}s.", wait_s));
        }
    }

    let client = reqwest::Client::builder()
        .user_agent("PoEEngine-Overlay/0.1 (contact: https://github.com/JoeMarsh/PoEEngine-Overlay)")
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;

    let search_url = format!(
        "{}/search/poe2/{}",
        TRADE2_API_BASE,
        encode_path_segment(league)
    );
    let body = json!({
        "query": query,
        "sort": { "price": "asc" }
    });

    let resp = client
        .post(&search_url)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Trade2 search request failed: {}", e))?;

    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let near_limit = parse_near_rate_limit(resp.headers());
    let status = resp.status();

    {
        let mut guard = limiter.lock().await;
        guard.record_response(
            if status.as_u16() == 429 {
                Some(retry_after.unwrap_or(15))
            } else {
                retry_after
            },
            near_limit,
        );
    }

    if status.as_u16() == 429 {
        return Err(format!(
            "GGG Trade2 rate limit hit (HTTP 429). Wait {}s before retrying.",
            retry_after.unwrap_or(15)
        ));
    }
    if !status.is_success() {
        return Err(format!("Trade2 search returned HTTP {}.", status));
    }

    let search_json: Value = resp.json().await.map_err(|e| e.to_string())?;
    let total = search_json
        .get("total")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let query_id = search_json
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ids: Vec<&str> = search_json
        .get("result")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .take(8)
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    if ids.is_empty() || query_id.is_empty() {
        return Ok((total, "No listings".to_string(), "None".to_string(), Vec::new()));
    }

    let fetch_url = format!(
        "{}/fetch/{}?query={}",
        TRADE2_API_BASE,
        ids.join(","),
        encode_path_segment(query_id)
    );
    let f_resp = client
        .get(&fetch_url)
        .send()
        .await
        .map_err(|e| format!("Trade2 fetch failed: {}", e))?;
    if !f_resp.status().is_success() {
        return Err(format!("Trade2 fetch returned HTTP {}.", f_resp.status()));
    }
    let fetch_json: Value = f_resp.json().await.map_err(|e| e.to_string())?;

    let mut samples: Vec<(f64, String)> = Vec::new();
    if let Some(arr) = fetch_json.get("result").and_then(|v| v.as_array()) {
        for entry in arr {
            let Some(price) = entry.pointer("/listing/price") else {
                continue;
            };
            let amt = price.get("amount").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let cur = price.get("currency").and_then(|v| v.as_str()).unwrap_or("");
            if amt <= 0.0 || cur.is_empty() {
                continue;
            }
            let div_eq = match cur {
                "divine" => amt,
                "exalted" => amt / ex_per_div.max(1.0),
                "chaos" => amt / chaos_per_div.max(1.0),
                "annul" => amt / 30.0,
                "vaal" => amt / 200.0,
                "regal" => amt / 300.0,
                "alch" => amt / 400.0,
                "mirror" => amt * 750.0,
                _ => amt / ex_per_div.max(1.0),
            };
            let short = match cur {
                "divine" => "Div",
                "exalted" => "Ex",
                "chaos" => "Chaos",
                other => other,
            };
            let lbl = if (amt - amt.round()).abs() < 1e-6 {
                format!("{} {}", amt.round() as i64, short)
            } else {
                format!("{:.1} {}", amt, short)
            };
            samples.push((div_eq, lbl));
        }
    }

    samples.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let min_lbl = samples
        .first()
        .map(|s| s.1.clone())
        .unwrap_or_else(|| "Unpriced".to_string());
    let med_lbl = samples
        .get(samples.len() / 2)
        .map(|s| s.1.clone())
        .unwrap_or_else(|| "Unpriced".to_string());
    let sample_labels = samples.into_iter().take(6).map(|s| s.1).collect();
    Ok((total, med_lbl, min_lbl, sample_labels))
}

/// Optional non-OAuth economy cache refresh from public `poe2scout` / `poe.ninja` endpoints.
pub async fn refresh_economy_cache(league: &str) -> Result<EconomyCache, String> {
    let client = reqwest::Client::builder()
        .user_agent("PoEEngine-Overlay/0.1 (https://poeengine.com)")
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;

    let mut prices: HashMap<String, EconomyPriceEntry> = HashMap::new();
    let mut ex_per_div = 150.0;
    let mut chaos_per_div = 45.0;

    // 1. Try poe2scout public API for PoE2 currency & unique prices (non-OAuth read-only GET)
    let scout_curr_url = format!(
        "https://poe2scout.com/api/items/currency/currency?league={}",
        encode_path_segment(league)
    );
    if let Ok(resp) = client.get(&scout_curr_url).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
                    for it in items {
                        let text = it
                            .get("text")
                            .or_else(|| it.get("name"))
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        let ex_val = it
                            .get("currentPrice")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.0);
                        if text.eq_ignore_ascii_case("Divine Orb") && ex_val > 5.0 {
                            ex_per_div = ex_val;
                        } else if text.eq_ignore_ascii_case("Chaos Orb") && ex_val > 0.1 {
                            chaos_per_div = (ex_per_div / ex_val).max(1.0);
                        }
                    }
                }
            }
        }
    }

    // Fetch Uniques, Runes/Soul Cores, Gems, and High-ilvl Bases from poe2scout (non-OAuth GET)
    let scout_endpoints = [
        ("unique/armour", "poe2scout"),
        ("unique/weapon", "poe2scout"),
        ("unique/accessory", "poe2scout"),
        ("unique/jewel", "poe2scout"),
        ("unique/flask", "poe2scout"),
        ("currency/runes", "poe2scout"),
        ("currency/soulcores", "poe2scout"),
        ("currency/uncutgems", "poe2scout"),
        ("currency/essences", "poe2scout"),
        ("currency/omens", "poe2scout"),
    ];
    for (subpath, src_lbl) in scout_endpoints {
        let url = format!(
            "https://poe2scout.com/api/items/{}?league={}",
            subpath,
            encode_path_segment(league)
        );
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>().await {
                    if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
                        for it in items {
                            let name = it
                                .get("name")
                                .or_else(|| it.get("text"))
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .trim();
                            let ex_val = it
                                .get("currentPrice")
                                .and_then(|x| x.as_f64())
                                .unwrap_or(0.0);
                            if !name.is_empty() && ex_val > 0.0 {
                                let div_val = ex_val / ex_per_div.max(1.0);
                                let chaos_val = div_val * chaos_per_div;
                                prices.insert(
                                    name.to_ascii_lowercase(),
                                    EconomyPriceEntry {
                                        name: name.to_string(),
                                        source: src_lbl.to_string(),
                                        chaos_value: (chaos_val * 10.0).round() / 10.0,
                                        divine_value: (div_val * 100.0).round() / 100.0,
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Also query poe.ninja PoE2 unique overview fallback if poe2scout returned empty
    if prices.is_empty() {
        for typ in ["UniqueWeapon", "UniqueArmour", "UniqueAccessory", "UniqueJewel"] {
            let url = format!(
                "https://poe.ninja/poe2/api/economy/exchange/current/overview?league={}&type={}",
                encode_path_segment(league),
                typ
            );
            if let Ok(resp) = client.get(&url).send().await {
                if resp.status().is_success() {
                    if let Ok(v) = resp.json::<Value>().await {
                        if let Some(lines) = v.get("lines").and_then(|x| x.as_array()) {
                            for ln in lines {
                                let name = ln
                                    .get("name")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .trim();
                                let chaos_val = ln
                                    .get("chaosValue")
                                    .and_then(|x| x.as_f64())
                                    .unwrap_or(0.0);
                                let div_val = ln
                                    .get("divineValue")
                                    .and_then(|x| x.as_f64())
                                    .unwrap_or(chaos_val / chaos_per_div.max(1.0));
                                if !name.is_empty() && (chaos_val > 0.0 || div_val > 0.0) {
                                    prices.insert(
                                        name.to_ascii_lowercase(),
                                        EconomyPriceEntry {
                                            name: name.to_string(),
                                            source: "poe.ninja".to_string(),
                                            chaos_value: chaos_val,
                                            divine_value: div_val,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    Ok(EconomyCache {
        league: league.to_string(),
        updated_unix: now_unix,
        ex_per_divine: ex_per_div,
        chaos_per_divine: chaos_per_div,
        prices,
    })
}
