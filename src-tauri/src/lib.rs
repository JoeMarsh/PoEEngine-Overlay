//! PoE Engine In-Game Upgrade Overlay (PoE2)
//! Native Rust + Tauri v2 backend directly linking `poe2_paste`, `poe2_moddb`,
//! `poe2_calcs`, `poe2_sim`, and `poe2_search`.

pub mod alt_guide;
mod campaign_log;
pub mod client_log;
mod copy_button;
pub mod craft_guide;
pub mod evaluator;
mod pob_lab;
mod local_equip;
pub mod hover_ocr;
mod loot_filter;
pub mod meta_scorer;
pub mod models;
pub mod pob_import;
pub mod pob_watcher;
pub mod price_check;
pub mod trade_sync;
#[cfg(windows)]
mod updater;
pub mod weakest_slots;
pub mod win_overlay;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use poe2_paste::{parse_clipboard_item, TemplateTable};
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::alt_guide::evaluate_alts_and_guides;
use crate::client_log::{
    find_client_txt_path, spawn_client_log_watcher, ClientGameStatus, ClientLogEvent,
};
use crate::craft_guide::{
    build_craft_plan_for_item, build_one_line_craft_hint, build_scratch_craft_plan_for_slot,
    load_embedded_craft_pools, CraftPlan, CraftPoolsCatalog,
};
use crate::evaluator::{evaluate_active_character, round2, summarize_parsed_item};
use crate::hover_ocr::capture_and_ocr_near_cursor;
use crate::meta_scorer::{load_embedded_meta_catalog, score_meta_value};
use crate::models::{
    CharacterProfile, MetaCatalog, OverlaySettings, OverlayVerdict, TargetGuide,
};
use crate::pob_import::{
    backfill_campaign_rewards, decode_pob_to_xml, equip_item_locally, fetch_pobbin_code,
    fetch_pobbin_or_passthrough,
    parse_pob_profile, parse_pobbin_id, parse_poeninja_character_url,
    parse_poeninja_title_chunk, profile_to_target_guide, scan_local_pob2_builds,
    LocalPobBuildFile,
};
use crate::pob_watcher::spawn_pob_folder_watcher;
use crate::price_check::{
    build_offline_price_verdict, build_trade2_price_query, refresh_economy_cache,
    run_live_trade2_price_check, EconomyCache, TradeRateLimiter,
};
use crate::trade_sync::{spawn_trade_sync_server, SyncSnapshotPayload, SyncStore};
use crate::weakest_slots::{rank_weakest_slots, WeakestSlotEntry};
use crate::win_overlay::{
    apply_no_activate_style, get_cursor_pos, get_window_rect,
    hide_window_native, is_mouse_side_button_down, verified_game_foreground, is_window_visible_native,
    open_url_in_browser, read_clipboard_text, set_click_through, should_auto_dismiss_overlay,
    show_window_no_activate, show_window_no_activate_in_place, smart_position_for_window_avoiding,
    start_native_window_drag, ScreenPoint, WorkRect,
};

static EMBEDDED_PASTE_BIN: &[u8] =
    include_bytes!("../../../Pathofexile2BuildEngine/native/poe2_wasm/data/paste_templates.bin");

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedData {
    pub active_build_id: String,
    pub profiles: Vec<CharacterProfile>,
    pub guides: Vec<TargetGuide>,
    pub settings: OverlaySettings,
    // Independent of the imported profile so a refresh cannot erase live awards.
    #[serde(default)]
    pub logged_rewards: BTreeMap<String, BTreeSet<String>>,
}

impl PersistedData {
    fn record_reward(&mut self, character: Option<&str>, objective: &str) -> bool {
        if let Some(name) = character {
            if let Some(profile) = self.profiles.iter().find(|p| p.id == self.active_build_id) {
                let ninja = parse_poeninja_character_url(&profile.source_url);
                let expected = ninja.as_ref().map_or(&profile.name, |url| &url.character);
                if !expected.eq_ignore_ascii_case(name) {
                    return false;
                }
            }
        }
        self.logged_rewards.entry(self.active_build_id.clone())
            .or_default().insert(objective.to_owned())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayStateView {
    pub preview_enabled: bool,
    pub active_build_id: String,
    pub logged_rewards: BTreeSet<String>,
    pub profiles: Vec<CharacterProfile>,
    pub guides: Vec<TargetGuide>,
    pub settings: OverlaySettings,
    pub weakest_slots: Vec<WeakestSlotEntry>,
    pub game_status: ClientGameStatus,
    pub template_count: usize,
    pub craft_pool_categories: usize,
    pub meta_archetype_count: usize,
    pub meta_unique_count: usize,
    pub economy_count: usize,
    pub economy_league: String,
    pub overlay_pinned: bool,
    pub last_verdict: Option<OverlayVerdict>,
}

pub struct AppState {
    pub table: Arc<TemplateTable>,
    pub meta_catalog: Arc<MetaCatalog>,
    pub craft_pools: Arc<CraftPoolsCatalog>,
    pub data: Arc<RwLock<PersistedData>>,
    pub economy: Arc<RwLock<EconomyCache>>,
    pub game_status: Arc<RwLock<ClientGameStatus>>,
    pub last_verdict: Arc<RwLock<Option<OverlayVerdict>>>,
    pub rate_limiter: Arc<tokio::sync::Mutex<TradeRateLimiter>>,
    pub sync_token: Arc<RwLock<String>>,
    pub overlay_pinned: Arc<AtomicBool>,
    pub overlay_card_visible: Arc<AtomicBool>,
    pub last_check_cursor: Arc<Mutex<Option<ScreenPoint>>>,
    pub data_dir: PathBuf,
}

impl AppState {
    pub fn new() -> Self {
        let table = Arc::new(
            TemplateTable::from_bytes(EMBEDDED_PASTE_BIN)
                .expect("Failed to decode embedded paste_templates.bin"),
        );
        let meta_catalog = Arc::new(load_embedded_meta_catalog());
        let craft_pools = Arc::new(load_embedded_craft_pools());
        let data_dir = resolve_data_dir();
        let _ = std::fs::create_dir_all(&data_dir);

        let mut persisted = load_persisted(&data_dir).unwrap_or_default();
        // Remove any legacy auto-seeded sample/demo profile cleanly
        persisted
            .profiles
            .retain(|p| p.source != "sample" && p.source != "demo" && p.id != "sample_deadeye_bow");
        if !persisted
            .profiles
            .iter()
            .any(|p| p.id == persisted.active_build_id)
        {
            persisted.active_build_id = persisted
                .profiles
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_default();
        }
        if persisted.settings.trade_sync_token.is_empty() {
            let mut secret = [0u8; 24];
            getrandom::fill(&mut secret).expect("Windows random source unavailable");
            persisted.settings.trade_sync_token = secret.iter().map(|b| format!("{b:02x}")).collect();
        }
        let sync_token = persisted.settings.trade_sync_token.clone();

        let economy = load_economy(&data_dir).unwrap_or_else(|| EconomyCache {
            league: persisted.settings.league.clone(),
            updated_unix: 0,
            ex_per_divine: persisted.settings.ex_per_divine,
            chaos_per_divine: persisted.settings.chaos_per_divine,
            prices: std::collections::HashMap::new(),
        });

        let detected_log = find_client_txt_path(if persisted.settings.client_log_path.is_empty() {
            None
        } else {
            Some(&persisted.settings.client_log_path)
        });
        let game_status = ClientGameStatus {
            log_path: detected_log.as_ref().map(|p| p.to_string_lossy().to_string()),
            watching: detected_log.is_some(),
            ..ClientGameStatus::default()
        };

        let initial_pinned = persisted.settings.overlay_pinned;
        Self {
            table,
            meta_catalog,
            craft_pools,
            data: Arc::new(RwLock::new(persisted)),
            economy: Arc::new(RwLock::new(economy)),
            game_status: Arc::new(RwLock::new(game_status)),
            last_verdict: Arc::new(RwLock::new(None)),
            rate_limiter: Arc::new(tokio::sync::Mutex::new(TradeRateLimiter::default())),
            sync_token: Arc::new(RwLock::new(sync_token)),
            overlay_pinned: Arc::new(AtomicBool::new(initial_pinned)),
            overlay_card_visible: Arc::new(AtomicBool::new(false)),
            last_check_cursor: Arc::new(Mutex::new(None)),
            data_dir,
        }
    }

    pub fn save_persisted(&self) {
        if let Ok(d) = self.data.read() {
            let path = self.data_dir.join("state.json");
            if let Ok(json) = serde_json::to_string_pretty(&*d) {
                let _ = std::fs::write(path, json);
            }
        }
    }

    pub fn save_economy(&self) {
        if let Ok(ec) = self.economy.read() {
            let path = self.data_dir.join("economy_cache.json");
            if let Ok(json) = serde_json::to_string(&*ec) {
                let _ = std::fs::write(path, json);
            }
        }
    }

    pub fn snapshot_view(&self) -> OverlayStateView {
        let d = self.data.read().unwrap();
        let ec = self.economy.read().unwrap();
        let gs = self.game_status.read().unwrap().clone();
        let mut last = self.last_verdict.read().unwrap().clone();

        let active = d
            .profiles
            .iter()
            .find(|p| p.id == d.active_build_id)
            .or_else(|| d.profiles.first());
        if pob_lab::enabled() {
            let tier = pob_lab::current_tier(&d.settings,&gs);
            last = last.filter(|v| v.comparison_context == pob_lab::context(active,&d.settings,&tier));
        }
        let active_guide = d
            .guides
            .iter()
            .find(|g| g.id == d.settings.active_guide_id)
            .or_else(|| d.guides.first());
        let weakest_slots = active
            .map(|p| {
                rank_weakest_slots(
                    &self.table,
                    p,
                    active_guide,
                    &d.settings.league,
                    &d.settings.mode,
                )
            })
            .unwrap_or_default();

        OverlayStateView {
            preview_enabled: pob_lab::enabled(),
            active_build_id: d.active_build_id.clone(),
            logged_rewards: d.logged_rewards.get(&d.active_build_id).cloned().unwrap_or_default(),
            profiles: d.profiles.clone(),
            guides: d.guides.clone(),
            settings: d.settings.clone(),
            weakest_slots,
            game_status: gs,
            template_count: self.table.template_count(),
            craft_pool_categories: self.craft_pools.categories.len(),
            meta_archetype_count: self.meta_catalog.archetypes.len(),
            meta_unique_count: self.meta_catalog.meta_uniques.len(),
            economy_count: ec.prices.len(),
            economy_league: ec.league.clone(),
            overlay_pinned: self.overlay_pinned.load(Ordering::Relaxed),
            last_verdict: last,
        }
    }
}

struct SyncAdapter {
    data: Arc<RwLock<PersistedData>>,
    data_dir: PathBuf,
    template_count: usize,
}

impl SyncStore for SyncAdapter {
    fn preview_profile(&self) -> Option<CharacterProfile> {
        let d = self.data.read().ok()?;
        if !d.settings.trade_sync_enabled || !pob_lab::enabled() { return None; }
        d.profiles.iter().find(|p| p.id == d.active_build_id && !p.pob_code.is_empty()).cloned()
    }

    fn get_snapshot(&self) -> SyncSnapshotPayload {
        let d = self.data.read().unwrap();
        SyncSnapshotPayload {
            active_build_id: d.active_build_id.clone(),
            builds: d.profiles.clone(),
            guides: d.guides.clone(),
        }
    }

    fn merge_profiles(&self, payload: SyncSnapshotPayload) -> Result<usize, String> {
        let mut d = self.data.write().map_err(|_| "Lock poisoned".to_string())?;
        let mut merged = 0usize;
        for mut incoming in payload.builds {
            backfill_campaign_rewards(&mut incoming);
            if let Some(existing) = d.profiles.iter_mut().find(|p| p.id == incoming.id) {
                *existing = incoming;
            } else {
                d.profiles.push(incoming);
            }
            merged += 1;
        }
        for g in payload.guides {
            if let Some(existing) = d.guides.iter_mut().find(|x| x.id == g.id) {
                *existing = g;
            } else {
                d.guides.push(g);
            }
        }
        if !payload.active_build_id.is_empty()
            && d.profiles.iter().any(|p| p.id == payload.active_build_id)
        {
            d.active_build_id = payload.active_build_id;
        }
        if let Ok(json) = serde_json::to_string_pretty(&*d) {
            let _ = std::fs::write(self.data_dir.join("state.json"), json);
        }
        Ok(merged)
    }

    fn template_count(&self) -> usize {
        self.template_count
    }
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("PoEEngine-Overlay");
    }
    std::env::temp_dir().join("PoEEngine-Overlay")
}

fn load_persisted(dir: &PathBuf) -> Option<PersistedData> {
    let raw = std::fs::read_to_string(dir.join("state.json")).ok()?;
    let mut data: PersistedData = serde_json::from_str(&raw).ok()?;
    for profile in &mut data.profiles {
        backfill_campaign_rewards(profile);
    }
    Some(data)
}

fn load_economy(dir: &PathBuf) -> Option<EconomyCache> {
    let raw = std::fs::read_to_string(dir.join("economy_cache.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Core 4-Layer Verdict Pipeline: runs completely locally in-process!
#[allow(clippy::too_many_arguments)]
pub fn evaluate_four_layers(
    tbl: &TemplateTable,
    meta_catalog: &MetaCatalog,
    econ_cache: &EconomyCache,
    raw_text: &str,
    active_profile: Option<&CharacterProfile>,
    all_profiles: &[CharacterProfile],
    guides: &[TargetGuide],
    settings: &OverlaySettings,
    run_combat_sim: bool,
) -> OverlayVerdict {
    evaluate_four_layers_with_source(
        tbl,
        meta_catalog,
        econ_cache,
        raw_text,
        active_profile,
        all_profiles,
        guides,
        settings,
        None,
        run_combat_sim,
        "manual",
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_four_layers_with_source(
    tbl: &TemplateTable,
    meta_catalog: &MetaCatalog,
    econ_cache: &EconomyCache,
    raw_text: &str,
    active_profile: Option<&CharacterProfile>,
    all_profiles: &[CharacterProfile],
    guides: &[TargetGuide],
    settings: &OverlaySettings,
    zone_auto_tier: Option<&str>,
    run_combat_sim: bool,
    check_source: &str,
) -> OverlayVerdict {
    let total_t0 = Instant::now();
    let parse_t0 = Instant::now();
    let mut parsed = parse_clipboard_item(tbl, raw_text);
    if check_source == "ocr" {
        crate::hover_ocr::reconcile_ocr_header_stats(tbl, raw_text, &mut parsed);
    }
    let parse_ms = round2(parse_t0.elapsed().as_secs_f64() * 1000.0);

    // Respect Client.txt auto zone tier when settings.combat_sim_tier == "auto"
    let effective_tier = if settings.combat_sim_tier.eq_ignore_ascii_case("auto") {
        zone_auto_tier.unwrap_or("auto")
    } else {
        &settings.combat_sim_tier
    };

    // Layer 1: Active Character Upgrade + Combat Sim
    let layer1 = active_profile.map(|prof| {
        evaluate_active_character(
            tbl,
            raw_text,
            &parsed,
            prof,
            &settings.mode,
            effective_tier,
            run_combat_sim,
        )
    });

    // Layer 2: Saved Alts & Target Guides
    let layer2 = evaluate_alts_and_guides(
        tbl,
        raw_text,
        &parsed,
        active_profile.map(|p| p.id.as_str()),
        all_profiles,
        guides,
        &settings.mode,
    );

    // Layer 3: Offline Known Meta Build + Stat-Weight Scoring
    let layer3 = score_meta_value(tbl, &parsed, meta_catalog);

    // Layer 4: Offline Economy Cache + Auto-Matched Trade2 URL
    let layer4 = build_offline_price_verdict(
        tbl,
        &parsed,
        &layer3,
        econ_cache,
        meta_catalog,
        &settings.league,
        settings.price_check_roll_buffer_pct,
    );

    let (verdict_code, verdict_label, verdict_reason) =
        synthesize_verdict(&parsed, layer1.as_ref(), &layer2, &layer3, &layer4);

    let l1_notes: Vec<String> = layer1
        .as_ref()
        .and_then(|a| a.craft_potential.as_ref())
        .map(|cp| cp.notes.clone())
        .unwrap_or_default();
    let craft_hint = build_one_line_craft_hint(&parsed, &l1_notes);
    let total_local_ms = round2(total_t0.elapsed().as_secs_f64() * 1000.0);

    OverlayVerdict {
        pob_metric: None,
        pob_after: None,
        comparison_context: pob_lab::context(active_profile, settings, effective_tier),
        verdict_code,
        verdict_label,
        verdict_reason,
        craft_hint,
        check_source: check_source.to_string(),
        raw_item_text: raw_text.to_string(),
        item: summarize_parsed_item(&parsed),
        layer1_active: layer1,
        layer2_alts_guides: layer2,
        layer3_meta: layer3,
        layer4_price: layer4,
        parse_ms,
        total_local_ms,
    }
}

fn synthesize_verdict(
    parsed: &poe2_paste::ParsedItem,
    l1: Option<&models::ActiveUpgradeVerdict>,
    l2: &models::AltAndGuideVerdict,
    l3: &models::MetaValueVerdict,
    l4: &models::PriceCheckVerdict,
) -> (String, String, String) {
    // 1. Active character upgrade check
    if let Some(a) = l1 {
        let is_same_equipped = !a.matched_slot.is_empty()
            && !a.old_item_name.is_empty()
            && a.old_item_name.eq_ignore_ascii_case(&parsed.name)
            && (a.old_item_base.is_empty() || a.old_item_base.eq_ignore_ascii_case(&parsed.base_name))
            && a.dps_pct.abs() < 0.8
            && a.ehp_pct.abs() < 0.8;

        if is_same_equipped {
            if let Some(ref cp) = a.craft_potential {
                if cp.composite_pct >= 1.8 && cp.gain_over_current >= 0.8 {
                    return (
                        "EQUIPPED".to_string(),
                        format!("EQUIPPED (+{:.1}% CRAFT)", cp.composite_pct),
                        format!(
                            "Currently saved in {} ({}). Craft gain: {}. If you swapped gear in-game, hover your new item and click Mark as Equipped.",
                            a.matched_slot,
                            a.old_item_name,
                            cp.notes.join(", ")
                        ),
                    );
                }
            }
            return (
                "EQUIPPED".to_string(),
                "EQUIPPED (0.0%)".to_string(),
                format!(
                    "Currently saved in {} ({}). If you swapped gear in-game, hover your new item and click Mark as Equipped.",
                    a.matched_slot, a.old_item_name
                ),
            );
        }

        let high_breakers: Vec<&str> = a
            .build_breakers
            .iter()
            .filter(|b| b.severity == "high")
            .map(|b| b.label.as_str())
            .collect();

        if a.composite_pct >= 1.5 {
            if high_breakers.is_empty() {
                return (
                    "EQUIP".to_string(),
                    format!("EQUIP (+{:.1}%)", a.composite_pct),
                    format!(
                        "Direct upgrade for {} ({} slot: DPS {:+.1}%, EHP {:+.1}%).",
                        a.build_name,
                        if a.matched_slot.is_empty() {
                            "Gear"
                        } else {
                            &a.matched_slot
                        },
                        a.dps_pct,
                        a.ehp_pct
                    ),
                );
            } else if a.composite_pct >= 3.0 {
                return (
                    "EQUIP_FIX".to_string(),
                    format!("UPGRADE (+{:.1}%) - FIX STATS", a.composite_pct),
                    format!(
                        "Strong upgrade, but resolve first: {}.",
                        high_breakers.join(", ")
                    ),
                );
            }
        }

        if let Some(ref cp) = a.craft_potential {
            if cp.composite_pct >= 1.8 && cp.gain_over_current >= 0.8 {
                return (
                    "CRAFT".to_string(),
                    format!("CRAFT -> +{:.1}%", cp.composite_pct),
                    format!(
                        "Becomes an upgrade after crafting: {}.",
                        cp.notes.join(", ")
                    ),
                );
            }
        }
    }

    // 2. Saved Alts & Target Guides
    if let Some(gm) = l2
        .guide_matches
        .iter()
        .find(|g| g.status == "unique_match")
    {
        return (
            "KEEP_GUIDE".to_string(),
            "KEEP FOR GUIDE".to_string(),
            format!("{}: {}", gm.label, gm.detail),
        );
    }
    if let Some(alt) = l2.best_alt_upgrades.first() {
        if alt.composite_pct >= 3.0 {
            return (
                "KEEP_ALT".to_string(),
                format!("KEEP FOR ALT (+{:.1}%)", alt.composite_pct),
                format!(
                    "Upgrade for {} ({}: DPS {:+.1}%, EHP {:+.1}%).",
                    alt.build_name, alt.matched_slot, alt.dps_pct, alt.ehp_pct
                ),
            );
        }
    }

    // 3. Meta Build Value / Cached Economy Price -> DO NOT VENDOR!
    let open_total = parsed.open_prefixes.unwrap_or(0) + parsed.open_suffixes.unwrap_or(0);
    if l3.do_not_vendor {
        let craft_hint = if !parsed.corrupted && !parsed.mirrored && open_total > 0 {
            format!(" ({} open affix slot(s))", open_total)
        } else {
            String::new()
        };
        return (
            "SELL".to_string(),
            format!("SELL - META {}/100", l3.score_100),
            format!("{}{}", l3.summary, craft_hint),
        );
    }
    if let Some(div) = l4.cached_divines {
        if div >= 0.15 {
            return (
                "SELL".to_string(),
                format!(
                    "SELL ({})",
                    l4.cached_label.as_deref().unwrap_or("Valuable")
                ),
                format!(
                    "Cached {} price estimate ({}).",
                    l4.cached_source.as_deref().unwrap_or("economy"),
                    l4.cached_label.as_deref().unwrap_or("")
                ),
            );
        }
    }

    // 4. High-tier craftable base with open affixes
    if !parsed.corrupted
        && !parsed.mirrored
        && open_total > 0
        && l3.high_tier_mod_count >= 2
        && l3.score_100 >= 45
    {
        return (
            "CRAFT".to_string(),
            format!("CRAFT BASE ({} T1/T2)", l3.high_tier_mod_count),
            format!(
                "{} open affix slot(s) with {} high-tier mods (Meta {}/100).",
                open_total, l3.high_tier_mod_count, l3.score_100
            ),
        );
    }

    // 5. Fallback: Vendor
    if let Some(a) = l1 {
        (
            "VENDOR".to_string(),
            format!("VENDOR ({:+.1}%)", a.composite_pct),
            format!(
                "Not an upgrade for {} (Meta {}/100, no alt/guide fit).",
                a.build_name, l3.score_100
            ),
        )
    } else {
        (
            "VENDOR".to_string(),
            format!("LOW VALUE (Meta {}/100)", l3.score_100),
            "No active character imported and low meta archetype score.".to_string(),
        )
    }
}

// =========================================================================
// Tauri v2 Commands
// =========================================================================

#[tauri::command]
fn get_overlay_state(state: State<'_, AppState>) -> OverlayStateView {
    state.snapshot_view()
}

// The shared PoB parser accepts bare item names and defaults them to Rare.
// Only a structured game/Trade or PoB copy can replace the last clipboard result.
fn is_item_copy(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
    if lines.peek().is_some_and(|l| l.starts_with("Item Class:")) {
        lines.next();
    }
    let Some(rarity) = lines.next().and_then(|l| l.strip_prefix("Rarity:")) else {
        return false;
    };
    if rarity.trim().is_empty() { return false; }
    lines.find(|l| *l != "--------").is_some_and(|l| !l.contains("://") && !l.starts_with("Item Level:"))
}

#[tauri::command]
fn check_item_text(
    raw_text: String,
    run_combat_sim: Option<bool>,
    check_source: Option<String>,
    state: State<'_, AppState>,
) -> Result<OverlayVerdict, String> {
    if raw_text.trim().is_empty() {
        return Err("Item text is empty.".to_string());
    }
    let d = state.data.read().map_err(|_| "State lock failed".to_string())?;
    let ec = state
        .economy
        .read()
        .map_err(|_| "Economy lock failed".to_string())?;
    let zone_tier = state
        .game_status
        .read()
        .ok()
        .filter(|g| g.zone_kind != "unknown")
        .map(|g| g.auto_sim_tier.clone());
    let active = d
        .profiles
        .iter()
        .find(|p| p.id == d.active_build_id)
        .or_else(|| d.profiles.first());
    let verdict = evaluate_four_layers_with_source(
        &state.table,
        &state.meta_catalog,
        &ec,
        &raw_text,
        active,
        &d.profiles,
        &d.guides,
        &d.settings,
        zone_tier.as_deref(),
        run_combat_sim.unwrap_or(true),
        check_source.as_deref().unwrap_or("manual"),
    );
    if let Ok(mut lv) = state.last_verdict.write() {
        *lv = Some(verdict.clone());
    }
    Ok(verdict)
}

#[tauri::command]
fn check_clipboard_now(state: State<'_, AppState>) -> Result<OverlayVerdict, String> {
    let raw = read_clipboard_text()
        .filter(|s| is_item_copy(s))
        .ok_or_else(|| "Copy an item first".to_string())?;
    check_item_text(raw, Some(true), Some("clipboard".to_string()), state)
}

#[tauri::command]
fn get_craft_plan_for_item(
    raw_text: String,
    state: State<'_, AppState>,
) -> Result<CraftPlan, String> {
    let d = state.data.read().map_err(|_| "Lock failed".to_string())?;
    let ec = state.economy.read().map_err(|_| "Lock failed".to_string())?;
    let active = d
        .profiles
        .iter()
        .find(|p| p.id == d.active_build_id)
        .or_else(|| d.profiles.first());
    Ok(build_craft_plan_for_item(
        &state.table,
        &state.craft_pools,
        &state.meta_catalog,
        &ec,
        &raw_text,
        active,
        &d.settings.league,
        &d.settings.mode,
    ))
}

#[tauri::command]
fn get_craft_plan_for_slot(
    slot: String,
    category: String,
    state: State<'_, AppState>,
) -> Result<CraftPlan, String> {
    let d = state.data.read().map_err(|_| "Lock failed".to_string())?;
    let ec = state.economy.read().map_err(|_| "Lock failed".to_string())?;
    let active = d
        .profiles
        .iter()
        .find(|p| p.id == d.active_build_id)
        .or_else(|| d.profiles.first())
        .ok_or_else(|| "No active character profile.".to_string())?;
    let active_guide = d
        .guides
        .iter()
        .find(|g| g.id == d.settings.active_guide_id)
        .or_else(|| d.guides.first());
    Ok(build_scratch_craft_plan_for_slot(
        &state.craft_pools,
        &ec,
        &slot,
        &category,
        active,
        active_guide,
        &d.settings.league,
        &d.settings.mode,
    ))
}

#[tauri::command]
async fn run_live_price_check(
    raw_text: String,
    state: State<'_, AppState>,
) -> Result<models::PriceCheckVerdict, String> {
    let (league, roll_buf, ex_per_div, chaos_per_div) = {
        let d = state.data.read().map_err(|_| "State lock failed".to_string())?;
        (
            d.settings.league.clone(),
            d.settings.price_check_roll_buffer_pct,
            d.settings.ex_per_divine,
            d.settings.chaos_per_divine,
        )
    };
    let mut parsed = parse_clipboard_item(&state.table, &raw_text);
    if state.last_verdict.read().ok().is_some_and(|last| {
        last.as_ref().is_some_and(|v| v.check_source == "ocr" && v.raw_item_text == raw_text)
    }) {
        crate::hover_ocr::reconcile_ocr_header_stats(&state.table, &raw_text, &mut parsed);
    }
    let meta = score_meta_value(&state.table, &parsed, &state.meta_catalog);
    let (query, url, summary, filters) =
        build_trade2_price_query(&state.table, &parsed, &meta, &league, roll_buf);

    let mut base = {
        let ec = state
            .economy
            .read()
            .map_err(|_| "Economy lock failed".to_string())?;
        build_offline_price_verdict(
            &state.table,
            &parsed,
            &meta,
            &ec,
            &state.meta_catalog,
            &league,
            roll_buf,
        )
    };
    base.trade2_url = url;
    base.trade2_summary = summary;
    base.auto_selected_filters = filters;

    match run_live_trade2_price_check(
        query,
        &league,
        ex_per_div,
        chaos_per_div,
        &state.rate_limiter,
    )
    .await
    {
        Ok((total, med, min, samples)) => {
            base.live_listing_count = Some(total);
            base.live_median_label = Some(med);
            base.live_min_label = Some(min);
            base.live_sample_prices = samples;
            base.live_status = "fetched".to_string();
            base.live_error = None;
            Ok(base)
        }
        Err(err) => {
            base.live_status = if err.contains("Rate limit") || err.contains("429") {
                "rate_limited"
            } else {
                "error"
            }
            .to_string();
            base.live_error = Some(err);
            Ok(base)
        }
    }
}

#[tauri::command]
async fn refresh_economy(state: State<'_, AppState>) -> Result<usize, String> {
    let league = {
        let d = state.data.read().map_err(|_| "State lock failed".to_string())?;
        d.settings.league.clone()
    };
    let fresh = refresh_economy_cache(&league).await?;
    let count = fresh.prices.len();
    {
        let mut ec = state
            .economy
            .write()
            .map_err(|_| "Economy lock failed".to_string())?;
        *ec = fresh;
    }
    state.save_economy();
    Ok(count)
}

#[tauri::command]
fn open_trade2_url(url: String) -> Result<(), String> {
    open_url_in_browser(&url)
}

#[tauri::command]
fn equip_last_item(
    slot_override: Option<String>,
    state: State<'_, AppState>,
) -> Result<OverlayStateView, String> {
    let lv = state
        .last_verdict
        .read()
        .map_err(|_| "Lock failed".to_string())?
        .clone()
        .ok_or_else(|| "No checked item to equip.".to_string())?;
    let l1 = lv
        .layer1_active
        .as_ref()
        .ok_or_else(|| "Import or select an active character first.".to_string())?;
    if l1.build_breakers.iter().any(|w| w.code.starts_with("req_")) {
        return Err("Item requirements not met.".to_string());
    }
    let slot = slot_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| l1.matched_slot.clone());
    if slot.is_empty() {
        return Err("Could not infer an equipment slot for this item.".to_string());
    }

    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        let active_id = d.active_build_id.clone();
        if pob_lab::enabled() {
            let tier = pob_lab::current_tier(&d.settings,&state.game_status.read().unwrap());
            let p = d.profiles.iter().find(|p| p.id == active_id);
            if lv.comparison_context != pob_lab::context(p,&d.settings,&tier)
                || (lv.pob_metric.is_some() && slot != l1.matched_slot) {
                return Err("Comparison changed. Check again.".into());
            }
        }
        if l1.build_id != active_id {
            return Err("Build changed. Check the item again.".to_string());
        }
        if let Some(prof) = d.profiles.iter_mut().find(|p| p.id == active_id) {
            let updated_export = if lv.pob_after.is_some() {
                Some(local_equip::replace(&prof.pob_code, &slot, &lv.raw_item_text)
                    .ok_or("Cannot update the active gear set. Import a fresh PoB2 export.")?)
            } else {
                None
            };
            equip_item_locally(
                prof,
                &slot,
                &lv.raw_item_text,
                l1.deltas.life,
                l1.deltas.es,
                l1.deltas.armour,
                l1.deltas.evasion,
                l1.deltas.spirit,
                l1.deltas.fire_res,
                l1.deltas.cold_res,
                l1.deltas.lightning_res,
                l1.deltas.chaos_res,
                l1.dps_pct,
            );
            if let Some(a) = &lv.pob_after {
                if let Some((code, id)) = updated_export {
                    if let Some(eq) = prof.equipped_slots.iter_mut().find(|e| e.slot==slot) {
                        let text = lv.raw_item_text.trim().replace('\r',"");
                        eq.raw = if text.starts_with("Item Class:") {
                            text.split_once('\n').map(|(_,s)|s.to_owned()).unwrap_or_default()
                        } else { text };
                        eq.item_id = id;
                        prof.pob_code = code;
                    }
                }
                prof.stats.life = a["Life"].as_f64().unwrap_or(prof.stats.life);
                prof.stats.energy_shield = a["EnergyShield"].as_f64().unwrap_or(prof.stats.energy_shield);
                prof.stats.spirit = a["Spirit"].as_f64().unwrap_or(prof.stats.spirit);
                prof.stats.armour = a["Armour"].as_f64().unwrap_or(prof.stats.armour);
                prof.stats.evasion = a["Evasion"].as_f64().unwrap_or(prof.stats.evasion);
                prof.stats.mana_regen = a["ManaRegenRecovery"].as_f64().unwrap_or(prof.stats.mana_regen);
                prof.stats.total_dps = a[lv.pob_metric.as_deref().unwrap_or("")].as_f64().unwrap_or(prof.stats.total_dps);
                let r = &mut prof.resistances;
                r.fire = a["FireResist"].as_f64().unwrap_or(r.fire);
                r.cold = a["ColdResist"].as_f64().unwrap_or(r.cold);
                r.lightning = a["LightningResist"].as_f64().unwrap_or(r.lightning);
                r.chaos = a["ChaosResist"].as_f64().unwrap_or(r.chaos);
                r.fire_overcap = a["FireResistOverCap"].as_f64().unwrap_or_default();
                r.cold_overcap = a["ColdResistOverCap"].as_f64().unwrap_or_default();
                r.lightning_overcap = a["LightningResistOverCap"].as_f64().unwrap_or_default();
                r.chaos_overcap = a["ChaosResistOverCap"].as_f64().unwrap_or_default();
                prof.stats.fire_res = r.fire;
                prof.stats.cold_res = r.cold;
                prof.stats.lightning_res = r.lightning;
            }
        }
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

fn normalize_source_url(url: &str) -> String {
    url.trim()
        .split('#')
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string()
}

/// Upsert a parsed profile cleanly (updates existing matching `source_url` or same `poe.ninja`
/// name in place, matching `PoEEngine-Trade`'s behavior).
fn upsert_profile(d: &mut PersistedData, mut prof: CharacterProfile, activate: bool) {
    let norm_url = normalize_source_url(&prof.source_url);
    if !norm_url.is_empty() {
        prof.source_url = norm_url.clone();
    }
    if let Some(pos) = d.profiles.iter().position(|b| {
        b.id == prof.id
            || (!norm_url.is_empty()
                && !b.source_url.is_empty()
                && normalize_source_url(&b.source_url).eq_ignore_ascii_case(&norm_url))
            || (prof.source == "poe.ninja"
                && b.source == "poe.ninja"
                && !prof.name.is_empty()
                && b.name.eq_ignore_ascii_case(&prof.name))
    }) {
        prof.id = d.profiles[pos].id.clone();
        d.profiles.remove(pos);
    }
    let pid = prof.id.clone();
    d.profiles.insert(0, prof);
    if d.profiles.len() > 20 {
        d.profiles.truncate(20);
    }
    if activate || d.active_build_id.is_empty() {
        d.active_build_id = pid;
    }
}

/// Open a visible Tauri WebView2 window to a `poe.ninja` character page (matching how
/// `PoEEngine-Trade` uses a live browser tab), let SvelteKit render the character (and let
/// the user sign in or click Copy PoB if needed), then capture the PoB2 code and close.
async fn capture_poeninja_via_webview(
    app: &AppHandle,
    url_str: &str,
    char_label: &str,
) -> Result<String, String> {
    let parsed_url: tauri::Url = url_str
        .parse()
        .map_err(|e| format!("Invalid poe.ninja URL: {}", e))?;

    if let Some(existing) = app.get_webview_window("poeninja_import") {
        let _ = existing.destroy();
    }

    let nonce = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1)
    );

    let init_script = format!(
        r##"(() => {{
  const NONCE = "{nonce}";
  if (window.__peNinjaBridgeInstalled === NONCE) return;
  window.__peNinjaBridgeInstalled = NONCE;

  const CHUNK_SIZE = 1200;
  let sending = false;
  let sentValue = "";

  function isPobbinUrl(v) {{
    return /^https?:\/\/(?:www\.)?pobb\.in\/[A-Za-z0-9_-]{{4,32}}(?:\/raw)?\/?(?:[?#].*)?$/i.test(v);
  }}

  async function looksLikeValidPobCode(candidate) {{
    const clean = String(candidate || "").trim().replace(/\s+/g, "");
    if (isPobbinUrl(clean)) return true;
    if (clean.length < 80 || !/^[A-Za-z0-9+/=_-]+$/.test(clean)) return false;
    if (typeof DecompressionStream === "undefined") {{
      return /^e[NJ]/.test(clean);
    }}
    try {{
      let b64 = clean.replace(/-/g, "+").replace(/_/g, "/");
      const pad = b64.length % 4;
      if (pad) b64 += "=".repeat(4 - pad);
      const bin = atob(b64);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      for (const fmt of ["deflate", "deflate-raw", "gzip"]) {{
        try {{
          const s = new Blob([bytes]).stream().pipeThrough(new DecompressionStream(fmt));
          const buf = await new Response(s).arrayBuffer();
          const txt = new TextDecoder("utf-8").decode(buf);
          if (txt.includes("<PathOfBuilding")) return true;
        }} catch {{}}
      }}
    }} catch {{}}
    return false;
  }}

  function setStatusText(msg) {{
    const el = document.getElementById("pe-overlay-import-banner");
    if (el) el.textContent = msg;
  }}

  function ensureBanner() {{
    if (!document.body || document.getElementById("pe-overlay-import-banner")) return;
    if (!/(^|\.)poe\.ninja$/i.test(location.hostname)) return;
    const div = document.createElement("div");
    div.id = "pe-overlay-import-banner";
    div.textContent = "PoE Engine Overlay: Waiting for PoB2 code (sign in or click Copy PoB if needed)...";
    Object.assign(div.style, {{
      position: "fixed",
      right: "16px",
      bottom: "16px",
      zIndex: "2147483647",
      padding: "9px 13px",
      borderRadius: "8px",
      border: "1px solid #c89b3c",
      background: "rgba(18, 16, 14, 0.96)",
      color: "#f5d78c",
      fontFamily: "Segoe UI, system-ui, sans-serif",
      fontSize: "12.5px",
      fontWeight: "600",
      boxShadow: "0 10px 28px rgba(0,0,0,0.65)",
      pointerEvents: "none",
    }});
    document.body.appendChild(div);
  }}

  function transmit(payload) {{
    const clean = String(payload || "").trim();
    if (!clean || sentValue === clean) return;
    sentValue = clean;
    sending = true;
    setStatusText("PoE Engine Overlay: Captured PoB2 code, importing...");
    const total = Math.max(1, Math.ceil(clean.length / CHUNK_SIZE));
    let pass = 0;
    function emitPass() {{
      if (pass >= 5) {{
        sending = false;
        return;
      }}
      pass++;
      for (let i = 0; i < total; i++) {{
        const part = clean.slice(i * CHUNK_SIZE, (i + 1) * CHUNK_SIZE);
        setTimeout(() => {{
          document.title = `PE_POB:${{NONCE}}:${{i}}/${{total}}:${{part}}`;
        }}, i * 55);
      }}
      setTimeout(emitPass, total * 55 + 450);
    }}
    emitPass();
  }}

  async function tryCandidate(raw) {{
    const val = String(raw || "").trim();
    if (!val || sending || val === sentValue) return false;
    if (await looksLikeValidPobCode(val)) {{
      transmit(val);
      return true;
    }}
    return false;
  }}

  // Passive tap on clipboard writes if user clicks "Copy PoB" on poe.ninja
  try {{
    const origWrite = navigator.clipboard?.writeText?.bind(navigator.clipboard);
    if (origWrite) {{
      navigator.clipboard.writeText = async (text) => {{
        tryCandidate(text).catch(() => {{}});
        return origWrite(text);
      }};
    }}
  }} catch {{}}

  function collectDomCandidates() {{
    const out = [];
    const seen = new Set();
    const push = (v) => {{
      const s = String(v || "").trim();
      if (s && !seen.has(s)) {{
        seen.add(s);
        out.push(s);
      }}
    }};
    const nodes = document.querySelectorAll(
      "input, textarea, a[href*='pobb.in'], [data-clipboard-text], [data-pob], [data-code]"
    );
    for (const el of nodes) {{
      if (el.tagName === "A") {{
        const href = el.getAttribute("href") || "";
        if (/pobb\.in\/[A-Za-z0-9_-]{{4,32}}/i.test(href)) push(href);
      }} else {{
        push(el.value);
        push(el.getAttribute("data-clipboard-text"));
        push(el.getAttribute("data-pob"));
        push(el.getAttribute("data-code"));
        push(el.getAttribute("value"));
      }}
    }}
    const html = document.documentElement?.innerHTML || "";
    const pobb = /https?:\/\/pobb\.in\/[A-Za-z0-9_-]{{4,32}}/i.exec(html);
    if (pobb) push(pobb[0]);
    const jsonHit = /"(?:pobCode|pathOfBuildingCode|pobExport|exportCode)"\s*:\s*"([A-Za-z0-9+/=_-]{{80,}})"/i.exec(html);
    if (jsonHit) push(jsonHit[1]);
    return out;
  }}

  async function scanLoop() {{
    if (!/(^|\.)poe\.ninja$/i.test(location.hostname)) return;
    ensureBanner();
    if (!/\/character\//i.test(location.pathname) || sending) return;
    const candidates = collectDomCandidates();
    for (const c of candidates) {{
      if (await tryCandidate(c)) return;
    }}
  }}

  setInterval(() => {{
    scanLoop().catch(() => {{}});
  }}, 600);
  window.addEventListener("DOMContentLoaded", () => {{
    ensureBanner();
    setTimeout(() => scanLoop().catch(() => {{}}), 500);
  }});
}})();"##,
        nonce = nonce
    );

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
    let tx_slot: Arc<Mutex<Option<tokio::sync::oneshot::Sender<Result<String, String>>>>> =
        Arc::new(Mutex::new(Some(tx)));
    let chunks_buf: Arc<Mutex<(usize, Vec<Option<String>>)>> =
        Arc::new(Mutex::new((0, Vec::new())));

    let tx_title = Arc::clone(&tx_slot);
    let chunks_title = Arc::clone(&chunks_buf);
    let nonce_title = nonce.clone();

    let win = tauri::WebviewWindowBuilder::new(
        app,
        "poeninja_import",
        tauri::WebviewUrl::External(parsed_url),
    )
    .title(&format!("PoE Engine - poe.ninja Import ({})", char_label))
    .inner_size(1040.0, 740.0)
    .center()
    .visible(true)
    .focused(true)
    .initialization_script(&init_script)
    .on_document_title_changed(move |webview_win, title| {
        let Some((idx, total, data)) = parse_poeninja_title_chunk(&title, &nonce_title) else {
            return;
        };
        let assembled_opt = {
            let Ok(mut guard) = chunks_title.lock() else {
                return;
            };
            if guard.0 != total || guard.1.len() != total {
                guard.0 = total;
                guard.1 = vec![None; total];
            }
            guard.1[idx] = Some(data.to_string());
            if guard.1.iter().all(|c| c.is_some()) {
                let joined: String = guard
                    .1
                    .iter()
                    .filter_map(|c| c.as_deref())
                    .collect();
                guard.0 = 0;
                guard.1.clear();
                Some(joined)
            } else {
                None
            }
        };

        if let Some(assembled) = assembled_opt {
            let trimmed = assembled.trim();
            let valid = parse_pobbin_id(trimmed).is_some() || decode_pob_to_xml(trimmed).is_ok();
            if valid {
                if let Ok(mut slot) = tx_title.lock() {
                    if let Some(sender) = slot.take() {
                        let _ = sender.send(Ok(trimmed.to_string()));
                        // Close off the synchronous WebView2 callback thread
                        tauri::async_runtime::spawn(async move {
                            let _ = webview_win.close();
                        });
                    }
                }
            }
        }
    })
    .build()
    .map_err(|e| format!("Could not open poe.ninja import window: {}", e))?;

    let tx_close = Arc::clone(&tx_slot);
    win.on_window_event(move |ev| {
        if matches!(
            ev,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) {
            if let Ok(mut slot) = tx_close.lock() {
                if let Some(sender) = slot.take() {
                    let _ = sender.send(Err(
                        "Import cancelled (poe.ninja window was closed before PoB2 code loaded)."
                            .to_string(),
                    ));
                }
            }
        }
    });

    match tokio::time::timeout(Duration::from_secs(120), rx).await {
        Ok(Ok(Ok(captured))) => {
            if let Some(id) = parse_pobbin_id(&captured) {
                fetch_pobbin_code(&id).await
            } else {
                Ok(captured)
            }
        }
        Ok(Ok(Err(err))) => Err(err),
        Ok(Err(_)) => Err("poe.ninja import window closed unexpectedly.".to_string()),
        Err(_) => {
            let _ = win.close();
            Err("Timed out waiting for poe.ninja character to load. Sign in on poe.ninja or copy the PoB2 code directly.".to_string())
        }
    }
}

#[tauri::command]
async fn import_character(
    input: String,
    name: Option<String>,
    as_guide: Option<bool>,
    make_active: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OverlayStateView, String> {
    let explicit_name = name
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let (raw, source, source_url, resolved_name) =
        if let Some(ninja) = parse_poeninja_character_url(&input) {
            let code = capture_poeninja_via_webview(&app, &ninja.url, &ninja.character).await?;
            let final_name = explicit_name.or(Some(ninja.character));
            (code, "poe.ninja".to_string(), ninja.url, final_name)
        } else {
            let (raw, source, source_url) = fetch_pobbin_or_passthrough(&input).await?;
            (raw, source, source_url, explicit_name)
        };

    let prof = parse_pob_profile(&raw, resolved_name.as_deref(), &source, &source_url)?;
    let add_as_guide = as_guide.unwrap_or(false);
    let activate = make_active.unwrap_or(!add_as_guide);

    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        if add_as_guide {
            let guide = profile_to_target_guide(&prof, &state.table);
            d.settings.active_guide_id = guide.id.clone();
            d.guides.insert(0, guide);
        } else {
            upsert_profile(&mut d, prof, activate);
        }
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
async fn refresh_character(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OverlayStateView, String> {
    let existing = {
        let d = state.data.read().map_err(|_| "Lock failed".to_string())?;
        d.profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| "Character profile not found.".to_string())?
    };

    let src = existing.source_url.trim();
    let (raw, source, source_url) = if let Some(ninja) = parse_poeninja_character_url(src) {
        let code = capture_poeninja_via_webview(&app, &ninja.url, &existing.name).await?;
        (code, "poe.ninja".to_string(), ninja.url)
    } else if let Some(pobb_id) = parse_pobbin_id(src) {
        let code = fetch_pobbin_code(&pobb_id).await?;
        (code, "pobb.in".to_string(), format!("https://pobb.in/{}", pobb_id))
    } else if existing.source == "pob_file" && !src.is_empty() {
        let xml = std::fs::read_to_string(src)
            .map_err(|e| format!("Could not re-read PoB2 XML file {}: {}", src, e))?;
        (xml, "pob_file".to_string(), src.to_string())
    } else {
        return Err(
            "This character has no poe.ninja, pobb.in, or local PoB2 XML link to refresh from."
                .to_string(),
        );
    };

    let mut refreshed = parse_pob_profile(&raw, Some(&existing.name), &source, &source_url)?;
    refreshed.id = existing.id.clone();

    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        let was_active = d.active_build_id == existing.id;
        upsert_profile(&mut d, refreshed, was_active);
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
fn scan_pob2_builds(state: State<'_, AppState>) -> Vec<LocalPobBuildFile> {
    let custom = state
        .data
        .read()
        .ok()
        .map(|d| d.settings.pob_builds_dir.clone())
        .unwrap_or_default();
    scan_local_pob2_builds(if custom.is_empty() { None } else { Some(&custom) })
}

#[tauri::command]
fn import_pob2_xml_file(
    path: String,
    as_guide: Option<bool>,
    state: State<'_, AppState>,
) -> Result<OverlayStateView, String> {
    let xml = std::fs::read_to_string(&path)
        .map_err(|e| format!("Could not read PoB2 XML file {}: {}", path, e))?;
    let stem = std::path::Path::new(&path)
        .file_stem()
        .and_then(|s| s.to_str());
    let prof = parse_pob_profile(&xml, stem, "pob_file", &path)?;
    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        if as_guide.unwrap_or(false) {
            let guide = profile_to_target_guide(&prof, &state.table);
            d.settings.active_guide_id = guide.id.clone();
            d.guides.insert(0, guide);
        } else {
            let pid = prof.id.clone();
            d.profiles.insert(0, prof);
            d.active_build_id = pid;
        }
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
fn set_active_character(id: String, state: State<'_, AppState>) -> Result<OverlayStateView, String> {
    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        if !d.profiles.iter().any(|p| p.id == id) {
            return Err("Character profile not found.".to_string());
        }
        d.active_build_id = id;
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
fn delete_character(id: String, state: State<'_, AppState>) -> Result<OverlayStateView, String> {
    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        d.profiles.retain(|p| p.id != id);
        d.logged_rewards.remove(&id);
        if d.active_build_id == id {
            d.active_build_id = d.profiles.first().map(|p| p.id.clone()).unwrap_or_default();
        }
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
fn delete_guide(id: String, state: State<'_, AppState>) -> Result<OverlayStateView, String> {
    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        d.guides.retain(|g| g.id != id);
        if d.settings.active_guide_id == id {
            d.settings.active_guide_id = d.guides.first().map(|g| g.id.clone()).unwrap_or_default();
        }
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
fn update_settings(
    app: AppHandle,
    settings: OverlaySettings,
    state: State<'_, AppState>,
) -> Result<OverlayStateView, String> {
    validate_buttons(&settings)?;
    let previous = state.data.read().map_err(|_| "Lock failed")?.settings.clone();
    configure_ocr(&app, Some(&previous), &settings)?;
    {
        let mut d = state.data.write().map_err(|_| "Lock failed".to_string())?;
        d.settings = settings.clone();
    }
    if let Ok(mut tok) = state.sync_token.write() {
        *tok = settings.trade_sync_token;
    }
    state.save_persisted();
    Ok(state.snapshot_view())
}

#[tauri::command]
fn set_overlay_pinned(pinned: bool, state: State<'_, AppState>) -> bool {
    state.overlay_pinned.store(pinned, Ordering::Relaxed);
    if let Ok(mut d) = state.data.write() {
        d.settings.overlay_pinned = pinned;
    }
    state.save_persisted();
    pinned
}

#[tauri::command]
fn set_hub_mode(in_hub: bool, app: AppHandle, state: State<'_, AppState>) {
    if in_hub {
        state.overlay_card_visible.store(false, Ordering::Relaxed);
        if let Some(win) = app.get_webview_window("main") {
            #[cfg(windows)]
            if let Ok(hwnd) = win.hwnd() {
                apply_no_activate_style(hwnd.0 as isize, false);
            }
            let _ = win.set_focus();
        }
    }
}

#[tauri::command]
fn dismiss_overlay_card(app: AppHandle, state: State<'_, AppState>) {
    state.overlay_card_visible.store(false, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("main") {
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            hide_window_native(hwnd.0 as isize);
        }
        let _ = win.hide();
    }
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn start_window_drag(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            start_native_window_drag(hwnd.0 as isize);
            return;
        }
        let _ = win.start_dragging();
    }
}

#[tauri::command]
fn set_click_through_mode(app: AppHandle, click_through: bool) {
    if let Some(win) = app.get_webview_window("main") {
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            set_click_through(hwnd.0 as isize, click_through);
        }
    }
}

fn dispatch_captured_item(
    app: &AppHandle,
    raw_text: String,
    source: &str,
    avoid_tooltip_rect: Option<WorkRect>,
) {
    let state = app.state::<AppState>();
    let verdict = {
        let d = state.data.read().unwrap();
        let ec = state.economy.read().unwrap();
        let zone_tier = state
            .game_status
            .read()
            .ok()
            .filter(|g| g.zone_kind != "unknown")
            .map(|g| g.auto_sim_tier.clone());
        let active = d
            .profiles
            .iter()
            .find(|p| p.id == d.active_build_id)
            .or_else(|| d.profiles.first());
        evaluate_four_layers_with_source(
            &state.table,
            &state.meta_catalog,
            &ec,
            &raw_text,
            active,
            &d.profiles,
            &d.guides,
            &d.settings,
            zone_tier.as_deref(),
            true,
            source,
        )
    };

    if let Ok(mut lv) = state.last_verdict.write() {
        *lv = Some(verdict.clone());
    }

    let cursor = get_cursor_pos();
    if let Ok(mut lc) = state.last_check_cursor.lock() {
        *lc = Some(cursor);
    }
    state.overlay_card_visible.store(true, Ordering::Relaxed);

    if let Some(win) = app.get_webview_window("main") {
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            apply_no_activate_style(hwnd.0 as isize, true);
            if state.overlay_pinned.load(Ordering::Relaxed) {
                // Keep the overlay locked at the user's dragged position when Pin is active
                show_window_no_activate_in_place(hwnd.0 as isize);
            } else {
                let pos = smart_position_for_window_avoiding(
                    hwnd.0 as isize,
                    avoid_tooltip_rect,
                    460,
                    560,
                );
                show_window_no_activate(hwnd.0 as isize, pos.x, pos.y);
            }
        }
        let _ = win.emit("overlay-verdict", &verdict);
    }
}

fn read_tooltip(app: &AppHandle) -> Option<(String, WorkRect)> {
    let state = app.state::<AppState>();
    let start = get_cursor_pos();
    let (overlay_hwnd, exclude_rect) = app
        .get_webview_window("main")
        .map(|win| {
            #[cfg(windows)]
            {
                if let Ok(h) = win.hwnd() {
                    let raw_h = h.0 as isize;
                    if is_window_visible_native(raw_h) {
                        return (Some(raw_h), get_window_rect(raw_h));
                    }
                }
                (None, None)
            }
            #[cfg(not(windows))]
            {
                let _ = win;
                (None, None)
            }
        })
        .unwrap_or((None, None));
    let captured = capture_and_ocr_near_cursor(&state.table, overlay_hwnd, exclude_rect)?;
    let end = get_cursor_pos();
    // Discard a result if the player moved on while OCR was running.
    if (start.x - end.x).abs() > 12 || (start.y - end.y).abs() > 12 {
        return None;
    }
    Some(captured)
}

fn validate_buttons(settings: &OverlaySettings) -> Result<(), String> {
    let extra = &settings.copy_button;
    if settings.check_game_copies && !extra.is_empty() {
        if copy_button::button_code(extra).is_none() {
            return Err("Choose a listed copy button.".into());
        }
        let same_keyboard = ocr_shortcut(settings)?.is_some_and(|key| {
            extra.parse::<Shortcut>().ok() == Some(key)
        });
        if same_keyboard || (settings.ocr_enabled && extra == &settings.mouse_hotkey) {
            return Err("Choose different buttons for copying and OCR.".into());
        }
    }
    Ok(())
}

fn ocr_shortcut(settings: &OverlaySettings) -> Result<Option<Shortcut>, String> {
    if !settings.ocr_enabled {
        return Ok(None);
    }
    let key = settings.check_hotkey.trim();
    if key.is_empty() {
        return match settings.mouse_hotkey.as_str() {
            "Mouse4" | "Mouse5" => Ok(None),
            _ => Err("Choose a mouse button or keyboard shortcut for OCR.".into()),
        };
    }
    let shortcut: Shortcut = key.parse().map_err(|_| "Invalid OCR shortcut. Try F8 or Alt+E.")?;
    if shortcut.key == Code::KeyC && shortcut.mods.contains(Modifiers::CONTROL) {
        return Err("Ctrl+C and Ctrl+Alt+C are reserved for copying items.".into());
    }
    Ok(Some(shortcut))
}

// Only OCR uses a registered shortcut. Let the native copy chord reach the game.
fn configure_ocr(app: &AppHandle, previous: Option<&OverlaySettings>, next: &OverlaySettings) -> Result<(), String> {
    let old = previous.and_then(|s| ocr_shortcut(s).ok().flatten());
    let new = ocr_shortcut(next)?;
    if old == new {
        return Ok(());
    }
    let manager = app.global_shortcut();
    if let Some(key) = new {
        let held = AtomicBool::new(false);
        manager.on_shortcut(key, move |app, _, ev| {
            let down = ev.state() == ShortcutState::Pressed;
            if !held.swap(down, Ordering::Relaxed) && down {
                let handle = app.clone();
                std::thread::spawn(move || trigger_ocr_check(&handle));
            }
        }).map_err(|_| "OCR shortcut unavailable. Choose another key.")?;
    }
    if let Some(key) = old {
        if manager.is_registered(key) && manager.unregister(key).is_err() {
            if let Some(key) = new {
                let _ = manager.unregister(key);
            }
            return Err("Could not release the previous OCR shortcut.".into());
        }
    }
    Ok(())
}

fn trigger_ocr_check(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(data) = state.data.read() else { return };
    let enabled = data.settings.ocr_enabled;
    let poe2_only = data.settings.poe2_focus_only;
    drop(data);
    if !enabled || (poe2_only && !verified_game_foreground()) {
        return;
    }
    let seq = win_overlay::clipboard_sequence();
    if let Some((txt, rect)) = read_tooltip(app) {
        if (!poe2_only || verified_game_foreground()) && seq == win_overlay::clipboard_sequence() {
            dispatch_captured_item(app, txt, "ocr", Some(rect));
        }
    }
}

pub fn run() {
    #[cfg(windows)]
    let Some(updates) = updater::Updater::bootstrap() else { return };
    let app_state = AppState::new();
    let (sync_enabled, sync_port, startup_settings) = {
        let d = app_state.data.read().unwrap();
        (
            d.settings.trade_sync_enabled,
            d.settings.trade_sync_port,
            d.settings.clone(),
        )
    };

    let sync_adapter = Arc::new(SyncAdapter {
        data: Arc::clone(&app_state.data),
        data_dir: app_state.data_dir.clone(),
        template_count: app_state.table.template_count(),
    });
    let sync_token_arc = Arc::clone(&app_state.sync_token);

    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(app_state)
        .setup(move |app| {
            #[cfg(windows)]
            app.manage(updates);
            // Optional opt-in local Trade Sync loopback bridge (127.0.0.1 only)
            if sync_enabled {
                spawn_trade_sync_server(sync_port, sync_token_arc, sync_adapter);
            }

            // System tray menu
            let show_item = MenuItem::with_id(app, "show", "Open Hub Drawer", true, None::<&str>)?;
            let clip_item = MenuItem::with_id(app, "check_clip", "Check Clipboard Item", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit PoE Engine Overlay", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &clip_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("PoE Engine Overlay (PoE2)")
                .on_menu_event(|app_handle, ev| match ev.id().as_ref() {
                    "show" => {
                        let st = app_handle.state::<AppState>();
                        st.overlay_card_visible.store(false, Ordering::Relaxed);
                        if let Some(win) = app_handle.get_webview_window("main") {
                            #[cfg(windows)]
                            if let Ok(hwnd) = win.hwnd() {
                                apply_no_activate_style(hwnd.0 as isize, false);
                                show_window_no_activate_in_place(hwnd.0 as isize);
                            }
                            let _ = win.show();
                            let _ = win.set_focus();
                            let _ = win.emit("open-hub", true);
                        }
                    }
                    "check_clip" => {
                        if let Some(raw) = read_clipboard_text().filter(|s| is_item_copy(s)) {
                            if let Some(win) = app_handle.get_webview_window("main") {
                                #[cfg(windows)]
                                if let Ok(hwnd) = win.hwnd() {
                                    show_window_no_activate_in_place(hwnd.0 as isize);
                                }
                                let _ = win.emit("check-text-request", raw);
                                let _ = win.show();
                            }
                        }
                    }
                    "quit" => {
                        app_handle.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app_handle = tray.app_handle();
                        let st = app_handle.state::<AppState>();
                        st.overlay_card_visible.store(false, Ordering::Relaxed);
                        if let Some(win) = app_handle.get_webview_window("main") {
                            #[cfg(windows)]
                            if let Ok(hwnd) = win.hwnd() {
                                apply_no_activate_style(hwnd.0 as isize, false);
                                show_window_no_activate_in_place(hwnd.0 as isize);
                            }
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app);

            if let Err(message) = validate_buttons(&startup_settings).and_then(|_| configure_ocr(app.handle(), None, &startup_settings)) {
                // A conflicting global shortcut must not prevent startup or native copy.
                eprintln!("{message}");
                app.state::<AppState>().data.write().unwrap().settings.ocr_enabled = false;
            }

            // Phase 2: Read-only Client.txt watcher (auto level-up + zone/sim tier switching)
            let h_log_res = app.handle().clone();
            let h_log_ev = app.handle().clone();
            spawn_client_log_watcher(
                move || {
                    let st = h_log_res.state::<AppState>();
                    let d = st.data.read().unwrap();
                    let active_lvl = d
                        .profiles
                        .iter()
                        .find(|p| p.id == d.active_build_id)
                        .map(|p| p.level)
                        .unwrap_or(90);
                    let p = find_client_txt_path(if d.settings.client_log_path.is_empty() {
                        None
                    } else {
                        Some(&d.settings.client_log_path)
                    });
                    (p, active_lvl)
                },
                move |path_str, ev| {
                    let st = h_log_ev.state::<AppState>();
                    match ev {
                        ClientLogEvent::CampaignReward { character, objective } => {
                            let update = {
                                let mut d = st.data.write().unwrap();
                                if !d.record_reward(character.as_deref(), objective) {
                                    return;
                                }
                                (d.active_build_id.clone(), d.logged_rewards[&d.active_build_id].clone())
                            };
                            st.save_persisted();
                            let _ = h_log_ev.emit("campaign-progress", update);
                        }
                        ClientLogEvent::LevelUp {
                            character,
                            level,
                            ..
                        } => {
                            if let Ok(mut d) = st.data.write() {
                                let active_id = d.active_build_id.clone();
                                if let Some(prof) = d.profiles.iter_mut().find(|p| p.id == active_id) {
                                    prof.level = level;
                                }
                            }
                            st.save_persisted();
                            if let Ok(mut gs) = st.game_status.write() {
                                gs.log_path = path_str;
                                gs.watching = true;
                                gs.last_level_up = Some(level);
                                gs.last_character = Some(character);
                                let _ = h_log_ev.emit("game-status-updated", gs.clone());
                            }
                        }
                        ClientLogEvent::ZoneEntered {
                            area,
                            zone_kind,
                            suggested_sim_tier,
                        } => {
                            if let Ok(mut gs) = st.game_status.write() {
                                gs.log_path = path_str;
                                gs.watching = true;
                                gs.current_area = area;
                                gs.zone_kind = zone_kind.to_string();
                                gs.auto_sim_tier = suggested_sim_tier.to_string();
                                let _ = h_log_ev.emit("game-status-updated", gs.clone());
                            }
                        }
                    }
                },
            );

            // Phase 2: Local PoB2 XML folder auto-watch (refreshes imported local XML on save)
            let h_pob_dir = app.handle().clone();
            let h_pob_ev = app.handle().clone();
            spawn_pob_folder_watcher(
                move || {
                    let st = h_pob_dir.state::<AppState>();
                    st.data
                        .read()
                        .ok()
                        .filter(|d| d.settings.pob_auto_watch)
                        .map(|d| d.settings.pob_builds_dir.clone())
                        .filter(|s| !s.is_empty())
                },
                move |modified_path| {
                    let st = h_pob_ev.state::<AppState>();
                    let watch_on = st
                        .data
                        .read()
                        .map(|d| d.settings.pob_auto_watch)
                        .unwrap_or(false);
                    if !watch_on {
                        return;
                    }
                    let Ok(xml) = std::fs::read_to_string(&modified_path) else {
                        return;
                    };
                    let stem = std::path::Path::new(&modified_path)
                        .file_stem()
                        .and_then(|s| s.to_str());
                    let Ok(mut updated) = parse_pob_profile(&xml, stem, "pob_file", &modified_path)
                    else {
                        return;
                    };
                    let mut changed = false;
                    if let Ok(mut d) = st.data.write() {
                        if let Some(existing) = d
                            .profiles
                            .iter_mut()
                            .find(|p| p.source_url.eq_ignore_ascii_case(&modified_path))
                        {
                            updated.id = existing.id.clone();
                            *existing = updated;
                            changed = true;
                        }
                    }
                    if changed {
                        st.save_persisted();
                        let _ = h_pob_ev.emit("state-refreshed", st.snapshot_view());
                    }
                },
            );

            // Phase 2 + Phase 3 unified watcher thread:
            // - Auto-dismiss overlay card on mouse move when unpinned
            // - Mouse4 / Mouse5 read-only edge-triggered hotkey check (PoE2 focused only)
            // - Optional one-shot check on the player’s Ctrl+Alt+C chord
            let handle_watch = app.handle().clone();
            std::thread::spawn(move || {
                let mut prev_mouse_down = false;
                let mut gate = copy_button::CopyGate::default();
                let mut binding = (0, 0);
                let mut watch_copy = true;

                loop {
                    std::thread::sleep(Duration::from_millis(if watch_copy { 12 } else { 65 }));
                    let st = handle_watch.state::<AppState>();
                    let (auto_dismiss, max_dist, mouse_btn, check_copies, mapped_key) = st
                        .data
                        .read()
                        .map(|d| {
                            (
                                d.settings.auto_dismiss_on_move,
                                d.settings.auto_dismiss_distance_px,
                                if d.settings.ocr_enabled { d.settings.mouse_hotkey.clone() } else { String::new() },
                                d.settings.check_game_copies,
                                copy_button::button_code(&d.settings.copy_button).unwrap_or(0),
                            )
                        })
                        .unwrap_or((true, 140, "none".to_string(), false, 0));

                    let cur = get_cursor_pos();

                    // 1. Auto-dismiss on mouse move when overlay card is visible & unpinned
                    // (keeps open while hovering the overlay or moving along the corridor toward it!)
                    if st.overlay_card_visible.load(Ordering::Relaxed)
                        && !st.overlay_pinned.load(Ordering::Relaxed)
                        && auto_dismiss
                    {
                        if let Some(a) = st.last_check_cursor.lock().ok().and_then(|g| *g) {
                            let overlay_rect = handle_watch
                                .get_webview_window("main")
                                .and_then(|win| {
                                    #[cfg(windows)]
                                    {
                                        win.hwnd().ok().and_then(|h| get_window_rect(h.0 as isize))
                                    }
                                    #[cfg(not(windows))]
                                    {
                                        let _ = win;
                                        None
                                    }
                                });
                            if should_auto_dismiss_overlay(a, cur, overlay_rect, max_dist) {
                                st.overlay_card_visible.store(false, Ordering::Relaxed);
                                if let Some(win) = handle_watch.get_webview_window("main") {
                                    #[cfg(windows)]
                                    if let Ok(hwnd) = win.hwnd() {
                                        hide_window_native(hwnd.0 as isize);
                                    }
                                    let _ = win.hide();
                                }
                            }
                        }
                    }

                    // 2. Optional Mouse4 / Mouse5 check hotkey (edge only, trigger_ocr_check applies focus setting)
                    {
                        let down = is_mouse_side_button_down(&mouse_btn);
                        if down && !prev_mouse_down {
                            let h = handle_watch.clone();
                            std::thread::spawn(move || trigger_ocr_check(&h));
                        }
                        prev_mouse_down = down;
                    }

                    watch_copy = check_copies;
                    copy_button::refresh(&handle_watch, &mut binding, if check_copies { mapped_key } else { 0 });
                    let mapped = copy_button::take_copy();
                    if !check_copies {
                        gate = copy_button::CopyGate::default();
                        continue;
                    }
                    // Sample the sequence first so a keydown between the two
                    // samples cannot silently become the next copy's baseline.
                    let seq = win_overlay::clipboard_sequence();
                    let down = win_overlay::advanced_copy_down();
                    let focused = (mapped.is_none() && !gate.needs_focus_check(down))
                        || verified_game_foreground();
                    if gate.poll(Instant::now(), down, focused, seq, mapped) {
                        if let Some(text) = win_overlay::read_game_copy(seq).filter(|s| is_item_copy(s)) {
                            dispatch_captured_item(&handle_watch, text, "hotkey", None);
                        } else {
                            let _ = handle_watch.emit("copy-button-error", "Item not read. Try Check clip.");
                        }
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(windows)]
            updater::update_status,
            #[cfg(windows)]
            updater::automatic_updates,
            #[cfg(windows)]
            updater::check_for_update,
            #[cfg(windows)]
            updater::restart_for_update,
            get_overlay_state,
            pob_lab::preview_swap,
            loot_filter::preview_loot_filter,
            loot_filter::save_loot_filter,
            check_item_text,
            check_clipboard_now,
            get_craft_plan_for_item,
            get_craft_plan_for_slot,
            run_live_price_check,
            refresh_economy,
            open_trade2_url,
            equip_last_item,
            import_character,
            refresh_character,
            scan_pob2_builds,
            import_pob2_xml_file,
            set_active_character,
            delete_character,
            delete_guide,
            update_settings,
            set_overlay_pinned,
            set_hub_mode,
            dismiss_overlay_card,
            quit_app,
            start_window_drag,
            set_click_through_mode,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PoE Engine Overlay");
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use crate::client_log::{classify_poe2_area, parse_client_log_line, ClientLogEvent};
    use crate::hover_ocr::{detect_poe2_tooltip_box, reconstruct_ocr_item_text, repair_ocr_line};
    use crate::pob_import::sample_starter_profile;
    use crate::price_check::{build_trade2_price_query, encode_trade2_query_slug};
    use crate::win_overlay::{compute_smart_overlay_position, is_poe2_process_or_title, WorkRect};
    use flate2::read::GzDecoder;
    use std::io::Read;

    #[test]
    fn log_rewards_survive_refresh_and_stay_with_the_selected_character() {
        let mut data = PersistedData::default();
        let mut profile = sample_starter_profile();
        profile.source_url = "https://poe.ninja/poe2/builds/league/character/account/RealName".into();
        upsert_profile(&mut data, profile.clone(), true);
        assert!(!data.record_reward(Some("Other"), "gembloom"));
        assert!(data.record_reward(Some("realname"), "gembloom"));
        assert!(!data.record_reward(Some("RealName"), "gembloom"));
        assert!(data.record_reward(None, "crowbell"));
        upsert_profile(&mut data, profile, true);
        let restored: PersistedData = serde_json::from_str(&serde_json::to_string(&data).unwrap()).unwrap();
        assert_eq!(restored.logged_rewards[&restored.active_build_id].len(), 2);
        data.active_build_id.clear();
        assert!(data.record_reward(None, "crowbell"));
        assert_eq!(data.logged_rewards[""].len(), 1);
    }

    fn load_test_fixtures() -> (
        TemplateTable,
        MetaCatalog,
        CraftPoolsCatalog,
        EconomyCache,
        CharacterProfile,
    ) {
        let tbl = TemplateTable::from_bytes(EMBEDDED_PASTE_BIN).expect("decode templates");
        let meta = load_embedded_meta_catalog();
        let pools = load_embedded_craft_pools();
        let econ = EconomyCache::default();
        let prof = sample_starter_profile();
        (tbl, meta, pools, econ, prof)
    }

    #[test]
    fn unrelated_clipboard_text_is_not_gear() {
        for bad in ["", "https://example.org", "some notes", "Rarity: Rare\n--------", "Item Class: Boots"] {
            assert!(!is_item_copy(bad));
        }
        assert!(is_item_copy("Item Class: Boots\r\nRarity: Rare\r\nExample\r\nMail Sabatons"));
        assert!(is_item_copy("Rarity: RARE\nExample\nZealot Bow"));
        assert!(is_item_copy("Item Class: Currency\nRarity: Currency\nRegal Orb"));
    }

    #[test]
    fn incomplete_copies_never_invent_affix_space_or_mod_odds() {
        let (tbl, meta, pools, econ, prof) = load_test_fixtures();
        let base = "Item Class: Bows\nRarity: Rare\nStorm Song\nZealot Bow\n--------\n";
        let mods = "76% increased Physical Damage\n+155 to Accuracy Rating\nAdds 25 to 48 Physical Damage\n26% increased Attack Speed\n+25 to Dexterity\n+10% to Fire Resistance";
        for level in ["", "Item Level: 82\n--------\n"] {
            let raw = format!("{base}{level}{mods}");
            let plan = build_craft_plan_for_item(&tbl, &pools, &meta, &econ, &raw,
                Some(&prof), "Standard", "balanced");
            assert_eq!(plan.craft_verdict, "CHECK_ITEM");
            assert!(plan.prefixes.is_empty() && plan.suffixes.is_empty());
            assert!(plan.target_hit_odds.is_empty());
            assert!(plan.steps.iter().all(|s| matches!(s.action.as_str(), "Verify" | "Quality/Runes")));
        }
        let raw = format!("{base}{{ Prefix Modifier \"Flaring\" (Tier: 1) }}\nAdds 25 to 48 Physical Damage");
        let plan = build_craft_plan_for_item(&tbl, &pools, &meta, &econ, &raw,
            Some(&prof), "Standard", "balanced");
        assert_eq!(plan.item_level, 0);
        assert!(plan.target_hit_odds.is_empty());
        assert_eq!(plan.craft_verdict, "CHECK_ITEM");
    }

    #[test]
    fn tooltip_requirements_damage_and_price_match_visible_headers() {
        let (tbl, meta, _, _, _) = load_test_fixtures();
        let lines = ["Storm Song", "FORGE MAUL", "TWO HAND MACE",
            "REQUIRES: LEVEL 45 8O STR 12 DEX", "PHYSICAL DAMAGE : 39−53",
            "ELEMENTAL DAMAGE: 4-5, 8-13", "COLD DAMAGE: 8-13",
            "ATTACKS PER SECOND: 1.16", "+12 TO STRENGTH"].map(String::from);
        let raw = reconstruct_ocr_item_text(&tbl, &lines, "Rare").unwrap();
        assert!(!raw.contains("Fire Damage"));
        let mut item = parse_clipboard_item(&tbl, &raw);
        crate::hover_ocr::reconcile_ocr_header_stats(&tbl, &raw, &mut item);
        assert_eq!(item.requirements.level, 45);
        assert_eq!(item.requirements.str_req, 80);
        assert_eq!(item.requirements.dex_req, 12);
        assert_eq!(item.item_level, 0);
        assert!((item.weapon_data.as_ref().unwrap().total_dps - 70.76).abs() < 0.1);
        let score = score_meta_value(&tbl, &item, &meta);
        let (query, _, _, _) = build_trade2_price_query(&tbl, &item, &score, "Standard", 0.85);
        assert_eq!(query["filters"]["equipment_filters"]["filters"]["dps"]["min"].as_f64(), Some(60.0));
        assert!(reconstruct_ocr_item_text(&tbl, &lines[..4], "Rare").is_none());
    }

    #[test]
    fn test_four_layer_active_bow_upgrade_and_sub_millisecond_fast_path() {
        let (tbl, meta, _pools, econ, prof) = load_test_fixtures();
        let settings = OverlaySettings::default();

        let big_bow = "\
Item Class: Bows
Rarity: Rare
Storm Song
Zealot Bow
--------
Quality: +20% (augmented)
Sockets: S S
--------
Item Level: 82
--------
{ Prefix Modifier \"Emperor's\" (Tier: 1) — Damage, Physical, Attack }
76(65-79)% increased Physical Damage
+155(135-169) to Accuracy Rating
{ Prefix Modifier \"Flaring\" (Tier: 1) — Damage, Physical, Attack }
Adds 25(20-27) to 48(41-52) Physical Damage
{ Suffix Modifier \"of Celebration\" (Tier: 1) — Attack, Speed }
26(26-27)% increased Attack Speed
";
        // Warm OnceLock once, then measure mean per-item fast-path latency across 10 runs (<1 ms target!)
        let _warm = evaluate_four_layers(
            &tbl,
            &meta,
            &econ,
            big_bow,
            Some(&prof),
            std::slice::from_ref(&prof),
            &[],
            &settings,
            false,
        );
        let t0 = Instant::now();
        let mut fast_v = evaluate_four_layers(
            &tbl,
            &meta,
            &econ,
            big_bow,
            Some(&prof),
            std::slice::from_ref(&prof),
            &[],
            &settings,
            false,
        );
        for _ in 0..9 {
            fast_v = evaluate_four_layers(
                &tbl,
                &meta,
                &econ,
                big_bow,
                Some(&prof),
                std::slice::from_ref(&prof),
                &[],
                &settings,
                false,
            );
        }
        let fast_ms = (t0.elapsed().as_secs_f64() * 1000.0) / 10.0;

        assert!(fast_v.item.has_advanced_mod_info);
        assert_eq!(fast_v.item.prefix_count, Some(2));
        assert_eq!(fast_v.item.suffix_count, Some(1));
        assert_eq!(fast_v.item.open_prefixes, Some(1));
        assert_eq!(fast_v.item.open_suffixes, Some(2));
        assert_eq!(fast_v.verdict_code, "EQUIP", "verdict: {:?}", fast_v.verdict_reason);
        assert!(!fast_v.craft_hint.is_empty());
        let l1 = fast_v.layer1_active.as_ref().expect("layer1");
        assert_eq!(l1.matched_slot, "Weapon 1");
        assert!(l1.dps_pct > 25.0, "expected big bow upgrade, got {}", l1.dps_pct);
        assert!(l1.craft_potential.is_some());
        assert!(fast_v.layer3_meta.score_100 >= 65);
        assert!(fast_ms < 1.0, "expected <1 ms fast path, got {:.3} ms", fast_ms);
        println!("Warm 4-layer fast path latency: {:.3} ms (parse {:.3} ms)", fast_ms, fast_v.parse_ms);

        // Full path WITH native poe2_sim Combat Sim
        let sim_v = evaluate_four_layers(
            &tbl,
            &meta,
            &econ,
            big_bow,
            Some(&prof),
            std::slice::from_ref(&prof),
            &[],
            &settings,
            true,
        );
        let sim = sim_v
            .layer1_active
            .as_ref()
            .and_then(|a| a.combat_sim.as_ref())
            .expect("combat sim");
        assert_eq!(sim.tier_label, "T15");
        assert!(sim.maps_per_hour > 0.0);
        assert!(sim.base_maps_per_hour > 0.0);
        assert_eq!(sim.boss_ttk_valid, sim.base_boss_kill_pct > 0.0 && sim.boss_kill_pct > 0.0);
        assert!((sim.maps_per_hour - sim.base_maps_per_hour - sim.d_maps_per_hour).abs() < 0.11);
        assert!(!sim_v.craft_hint.contains("open prefix"));
        println!("Warm 4-layer + poe2_sim latency: {:.3} ms (sim {:.3} ms)", sim_v.total_local_ms, sim.elapsed_ms);
    }

    #[test]
    fn test_layer3_prevents_vendoring_off_build_meta_caster_wand() {
        let (tbl, meta, _pools, econ, deadeye_prof) = load_test_fixtures();
        let settings = OverlaySettings::default();

        let god_wand = "\
Item Class: Wands
Rarity: Rare
Brimstone Call
Attuned Wand
--------
Item Level: 82
--------
{ Prefix Modifier \"Archmage's\" (Tier: 1) — Caster, Damage }
98(90-109)% increased Spell Damage
{ Prefix Modifier \"Lightning\" (Tier: 1) — Elemental, Lightning, Caster }
+4(4) to Level of all Lightning Spell Skills
{ Suffix Modifier \"of Quickening\" (Tier: 1) — Caster, Speed }
24(22-25)% increased Cast Speed
{ Suffix Modifier \"of Unmaking\" (Tier: 1) — Critical, Caster }
36(35-38)% increased Critical Hit Chance for Spells
";
        let v = evaluate_four_layers(
            &tbl,
            &meta,
            &econ,
            god_wand,
            Some(&deadeye_prof),
            std::slice::from_ref(&deadeye_prof),
            &[],
            &settings,
            false,
        );
        assert!(v.layer3_meta.do_not_vendor);
        assert!(v.layer3_meta.score_100 >= 70);
        assert_eq!(v.verdict_code, "SELL");
        assert!(!v.layer4_price.auto_selected_filters.is_empty());
    }

    #[test]
    fn test_weakest_slots_and_craft_guide_real_mod_pools() {
        let (tbl, meta, pools, econ, prof) = load_test_fixtures();
        assert!(pools.categories.len() >= 20, "expected >=20 craft pool categories");

        // Weakest slots ranking + Buy URLs
        let ranked = rank_weakest_slots(&tbl, &prof, None, "Conquerors of Wraeclast", "balanced");
        assert!(ranked.len() >= 4);
        assert!(ranked[0].headroom >= ranked.last().unwrap().headroom);
        assert!(ranked[0].buy_url.starts_with("https://www.pathofexile.com/trade2/search/poe2/"));

        // Craft plan from hovered unfinished T1 Bow (2P / 1S -> 1 Open Prefix, 2 Open Suffixes)
        let bow = "\
Item Class: Bows
Rarity: Rare
Storm Song
Zealot Bow
--------
Quality: +10% (augmented)
Sockets: S S
--------
Item Level: 82
--------
{ Prefix Modifier \"Emperor's\" (Tier: 1) — Damage, Physical, Attack }
76(65-79)% increased Physical Damage
+155(135-169) to Accuracy Rating
{ Prefix Modifier \"Flaring\" (Tier: 1) — Damage, Physical, Attack }
Adds 25(20-27) to 48(41-52) Physical Damage
{ Suffix Modifier \"of Celebration\" (Tier: 1) — Attack, Speed }
26(26-27)% increased Attack Speed
";
        let plan = build_craft_plan_for_item(
            &tbl,
            &pools,
            &meta,
            &econ,
            bow,
            Some(&prof),
            "Conquerors of Wraeclast",
            "balanced",
        );
        assert!(plan.craftable);
        assert_eq!(plan.prefixes.len(), 3);
        assert_eq!(plan.suffixes.len(), 3);
        assert_eq!(plan.prefixes[2].status, "open");
        assert_eq!(plan.suffixes[1].status, "open");
        assert!(plan.guaranteed_gain_summary.is_some());
        assert!(!plan.target_hit_odds.is_empty());
        assert!(plan.steps.len() >= 2);

        // From-scratch craft plan for Boots slot
        let scratch = build_scratch_craft_plan_for_slot(
            &pools,
            &econ,
            "Boots",
            "armour.boots",
            &prof,
            None,
            "Conquerors of Wraeclast",
            "balanced",
        );
        assert_eq!(scratch.mode, "scratch");
        assert!(scratch.recommended_ilvl >= 75);
        assert!(scratch.steps.len() >= 4);
        assert!(scratch.compare_buy_url.starts_with("https://www.pathofexile.com/trade2/search/poe2/"));
    }

    #[test]
    fn test_client_log_parser_and_hover_ocr_pipeline() {
        let (tbl, _, _, _, _) = load_test_fixtures();

        // Client.txt level-up + zone detection
        let lvl_line = "2026/12/26 20:14:02 123456 cff94592 [INFO Client 9012] : ArrowQueen (Deadeye) is now level 89";
        assert_eq!(
            parse_client_log_line(lvl_line, 88),
            Some(ClientLogEvent::LevelUp {
                character: "ArrowQueen".to_string(),
                class_name: "Deadeye".to_string(),
                level: 89
            })
        );
        let boss_line = "2026/12/26 20:15:10 123456 cff94592 [INFO Client 9012] : You have entered The Burning Monolith.";
        assert_eq!(
            parse_client_log_line(boss_line, 89),
            Some(ClientLogEvent::ZoneEntered {
                area: "The Burning Monolith".to_string(),
                zone_kind: "pinnacle",
                suggested_sim_tier: "uber"
            })
        );
        assert_eq!(classify_poe2_area("Clearfell Encampment", 12), ("hideout", "campaign"));
        assert_eq!(classify_poe2_area("Ogham Manor", 18), ("campaign", "campaign"));
        assert_eq!(classify_poe2_area("Savannah", 88), ("maps", "t15"));

        // Hover OCR line repair & item reconstruction
        assert_eq!(repair_ocr_line("+7O to maximum Life"), "+70 to maximum Life");
        let ocr_lines = vec![
            "Entropy Band".to_string(),
            "Amethyst Ring".to_string(),
            "Item Level: 82".to_string(),
            "+13% to Chaos Resistance".to_string(),
            "+7O to maximum Life".to_string(),
            "+42% to Fire Resistance".to_string(),
        ];
        let recon = reconstruct_ocr_item_text(&tbl, &ocr_lines, "Rare").expect("reconstruct");
        let parsed = parse_clipboard_item(&tbl, &recon);
        assert_eq!(parsed.base_name, "Amethyst Ring");
        assert!(parsed.mods.iter().any(|m| tbl.stat_name(m.stat_id) == "Life" && m.value == 70.0));

        // Tooltip dark box detection on synthetic 300x200 BGRA frame with dark Rare tooltip
        let mut frame = vec![180u8; 300 * 200 * 4]; // bright game background
        for y in 30..160 {
            for x in 40..250 {
                let idx = (y * 300 + x) * 4;
                if y < 55 {
                    // Gold rare title tint inside header
                    frame[idx] = 20;
                    frame[idx + 1] = 170;
                    frame[idx + 2] = 215;
                    frame[idx + 3] = 255;
                } else {
                    frame[idx] = 10;
                    frame[idx + 1] = 10;
                    frame[idx + 2] = 12;
                    frame[idx + 3] = 255;
                }
            }
        }
        // Make top header rows dark outside title letters so row_bounds spans full tooltip height
        for y in 30..55 {
            for x in 40..250 {
                if x < 110 || x > 140 {
                    let idx = (y * 300 + x) * 4;
                    frame[idx] = 10;
                    frame[idx + 1] = 10;
                    frame[idx + 2] = 12;
                }
            }
        }
        let tbox = detect_poe2_tooltip_box(&frame, 300, 200).expect("detect tooltip");
        assert_eq!(tbox.inferred_rarity, "Rare");
        assert!(tbox.w >= 160 && tbox.h >= 100);
    }

    #[test]
    fn test_pob_xml_import_trade2_b64gzip_and_overlay_positioning() {
        let sample_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PathOfBuilding2>
  <Build level="92" className="Witch" ascendClassName="Abyssal Lich" mainSocketGroup="1">
    <PlayerStat stat="Life" value="2100"/>
    <PlayerStat stat="EnergyShield" value="4400"/>
    <PlayerStat stat="FullDPS" value="320000"/>
    <PlayerStat stat="FireResist" value="75"/>
    <PlayerStat stat="FireResistOverCap" value="22"/>
    <PlayerStat stat="ColdResist" value="75"/>
    <PlayerStat stat="LightningResist" value="75"/>
    <PlayerStat stat="ChaosResist" value="40"/>
  </Build>
  <Skills>
    <Skill enabled="true"><Gem nameSpec="Arc" enabled="true"/></Skill>
  </Skills>
  <Items activeItemSet="1">
    <Item id="1">Rarity: RARE
Test Ring
Ruby Ring
Item Level: 80
Implicits: 1
+25% to Fire Resistance
+80 to maximum Life</Item>
    <ItemSet id="1">
      <Slot name="Ring 1" itemId="1"/>
    </ItemSet>
  </Items>
</PathOfBuilding2>"#;
        let prof = parse_pob_profile(sample_xml, None, "pob", "").expect("parse xml");
        assert_eq!(prof.ascendancy, "Abyssal Lich");
        assert_eq!(prof.main_skill, "Arc");
        assert_eq!(prof.level, 92);
        assert_eq!(prof.equipped_slots.len(), 1);

        let (tbl, meta, _, _, _) = load_test_fixtures();
        let parsed = parse_clipboard_item(
            &tbl,
            "Item Class: Rings\nRarity: Rare\nTest\nAmethyst Ring\n--------\n+95 to maximum Life\n+42% to Fire Resistance\n",
        );
        let mv = score_meta_value(&tbl, &parsed, &meta);
        let (q, url, _sum, _filters) =
            build_trade2_price_query(&tbl, &parsed, &mv, "Standard", 0.85);
        let slug = encode_trade2_query_slug(&q).unwrap();
        assert!(url.ends_with(&slug));
        let gz = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(&slug)
            .unwrap();
        let mut decoded = String::new();
        GzDecoder::new(&gz[..]).read_to_string(&mut decoded).unwrap();
        assert!(decoded.contains("accessory.ring"));

        let work = WorkRect { left: 0, top: 0, right: 1920, bottom: 1040 };
        let p_left = compute_smart_overlay_position(ScreenPoint { x: 300, y: 500 }, work, 460, 580);
        assert!(p_left.x >= 300 + 280);
        assert!(is_poe2_process_or_title("PathOfExileSteam.exe", "Path of Exile 2"));
        assert!(!is_poe2_process_or_title("chrome.exe", "Google Chrome"));

        // Ultrawide 21:9 (3440x1440), Super-Ultrawide 32:9 (5120x1440), 4K 200% DPI, and negative left monitor
        let uw_21_9 = WorkRect { left: 0, top: 0, right: 3440, bottom: 1400 };
        let p_uw = compute_smart_overlay_position(ScreenPoint { x: 2800, y: 700 }, uw_21_9, 575, 700);
        assert!(p_uw.x + 575 <= 2800, "ultrawide right-edge cursor should flip overlay left");
        assert!(p_uw.x >= 0 && p_uw.y >= 0 && p_uw.y + 700 <= 1400);

        let uw_32_9 = WorkRect { left: 0, top: 0, right: 5120, bottom: 1400 };
        let p_suw = compute_smart_overlay_position(ScreenPoint { x: 2560, y: 700 }, uw_32_9, 575, 700);
        assert!(p_suw.x >= 2560 + 350 && p_suw.x + 575 <= 5120);

        let four_k = WorkRect { left: 0, top: 0, right: 3840, bottom: 2120 };
        let p_4k = compute_smart_overlay_position(ScreenPoint { x: 3600, y: 1950 }, four_k, 920, 1120);
        assert!(p_4k.x + 920 <= 3840 && p_4k.y + 1120 <= 2120);

        let neg_left = WorkRect { left: -2560, top: 0, right: 0, bottom: 1440 };
        let p_neg = compute_smart_overlay_position(ScreenPoint { x: -400, y: 700 }, neg_left, 460, 580);
        assert!(p_neg.x >= -2560 && p_neg.x + 460 <= 0);
        let (cx, cy, cw, ch) =
            crate::win_overlay::compute_ocr_capture_rect(ScreenPoint { x: -1280, y: 720 }, neg_left);
        assert!(cx >= -2560 && cx + cw <= 0 && cy >= 0 && cy + ch <= 1440);

        // Safe-corridor auto-dismiss: moving toward or hovering the overlay keeps it open; moving away hides it
        let ov_r = WorkRect { left: 400, top: 200, right: 860, bottom: 880 };
        let anchor = ScreenPoint { x: 1300, y: 600 };
        assert!(!should_auto_dismiss_overlay(anchor, ScreenPoint { x: 1050, y: 580 }, Some(ov_r), 140));
        assert!(!should_auto_dismiss_overlay(anchor, ScreenPoint { x: 600, y: 400 }, Some(ov_r), 140));
        assert!(should_auto_dismiss_overlay(anchor, ScreenPoint { x: 1700, y: 1100 }, Some(ov_r), 140));
    }

    #[test]
    fn test_poeninja_url_parsing_chunk_bridge_and_steam_vdf() {
        let prof_url = parse_poeninja_character_url(
            "https://poe.ninja/poe2/profile/ExampleAccount-1234/conquerorsofwraeclast/character/SampleChar",
        )
        .expect("parse profile url");
        assert_eq!(prof_url.character, "SampleChar");
        assert_eq!(
            prof_url.url,
            "https://poe.ninja/poe2/profile/ExampleAccount-1234/conquerorsofwraeclast/character/SampleChar"
        );

        let builds_url = parse_poeninja_character_url(
            "https://poe.ninja/poe2/builds/conquerorsofwraeclast/character/ExampleAccount-1234/SampleChar?i=0",
        )
        .expect("parse builds url");
        assert_eq!(builds_url.character, "SampleChar");

        assert!(parse_poeninja_character_url("https://example.com/character/Foo").is_none());

        let (idx, total, data) =
            parse_poeninja_title_chunk("PE_POB:abc123:1/3:hello_chunk", "abc123")
                .expect("parse chunk");
        assert_eq!((idx, total, data), (1, 3, "hello_chunk"));
        assert!(parse_poeninja_title_chunk("PE_POB:wrong:0/1:x", "abc123").is_none());

        let vdf = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
	}
	"1"
	{
		"path"		"F:\\SteamLibrary"
	}
}"#;
        let libs = crate::client_log::parse_steam_library_paths_from_vdf(vdf);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[1], PathBuf::from(r"F:\SteamLibrary"));
    }

    #[test]
    fn test_hover_ocr_all_caps_forge_maul_header_expansion_and_overlay_masking() {
        let (tbl, _meta, _pools, _econ, prof) = load_test_fixtures();

        // Exact ALL-CAPS WinRT OCR lines from live PoE2 Dire Roar / Forge Maul tooltip
        let forge_maul_ocr = vec![
            "DIRE ROAR".to_string(),
            "FORGE MAUL".to_string(),
            "TWO HAND MACE".to_string(),
            "PHYSICAL DAMAGE: 25-35".to_string(),
            "FIRE DAMAGE: 5-10".to_string(),
            "CRITICAL HIT CHANCE: 5.00%".to_string(),
            "ATTACKS PER SECOND: 1.10".to_string(),
            "REQUIRES: LEVEL 11, 23 STR".to_string(),
            "CRUSHES ENEMIES ON HIT".to_string(),
            "15% INCREASED PHYSICAL DAMAGE".to_string(),
            "ADDS 5 TO 10 FIRE DAMAGE".to_string(),
            "+19 TO ACCURACY RATING".to_string(),
            "+11% TO CRITICAL DAMAGE BONUS".to_string(),
            "+12 TO STRENGTH".to_string(),
            "GAIN 4 MANA PER ENEMY KILLED".to_string(),
        ];
        let recon = reconstruct_ocr_item_text(&tbl, &forge_maul_ocr, "Rare")
            .expect("reconstruct ALL-CAPS Forge Maul");
        let parsed = parse_clipboard_item(&tbl, &recon);
        assert_eq!(parsed.name, "Dire Roar");
        assert_eq!(parsed.base_name, "Forge Maul");
        assert_eq!(parsed.item_class, "Two Hand Maces");
        assert_eq!(parsed.requirements.level, 11);
        assert_eq!(parsed.requirements.str_req, 23);
        let wd = parsed.weapon_data.as_ref().expect("weapon_data computed");
        assert!(
            (wd.total_dps - 41.25).abs() < 1.5,
            "expected ~41.25 DPS matching Ctrl+Alt+C, got {:.2}",
            wd.total_dps
        );

        let l1 = evaluate_active_character(&tbl, &recon, &parsed, &prof, "balanced", "off", false);
        assert_eq!(l1.matched_slot, "Weapon 1");

        // Garbled partial crop without base or class must return None (never show fake "Pin" card)
        let garbled = vec![
            "Pin".to_string(),
            "REQUIRES: LEVEL 11, 23 STR".to_string(),
            "+12 TO STRENGTH".to_string(),
            "GAIN 4 MANA PER ENEMY KILLED".to_string(),
        ];
        assert!(reconstruct_ocr_item_text(&tbl, &garbled, "Rare").is_none());

        // Overlay masking + gold header expansion + Shift-Compare cursor disambiguation
        let (w, h) = (900u32, 700u32);
        let mut frame = vec![140u8; (w * h * 4) as usize];
        // Left dark box: our own overlay window (must be masked out!)
        for y in 200..650 {
            for x in 30..310 {
                let i = ((y * w + x) * 4) as usize;
                frame[i] = 20;
                frame[i + 1] = 20;
                frame[i + 2] = 22;
            }
        }
        crate::hover_ocr::mask_rect_in_bgra(
            &mut frame,
            0,
            0,
            w,
            h,
            WorkRect { left: 30, top: 200, right: 310, bottom: 650 },
        );
        // Right PoE2 Rare tooltip: gold header bar y=80..155, separator y=156..158, dark body y=159..520
        for y in 80..155 {
            for x in 420..820 {
                let i = ((y * w + x) * 4) as usize;
                frame[i] = 25;   // B
                frame[i + 1] = 70; // G (warm dark gold header)
                frame[i + 2] = 95; // R
            }
        }
        // Bright gold border + title pixels in header
        for x in 420..820 {
            let i = ((80 * w + x) * 4) as usize;
            frame[i] = 70; frame[i + 1] = 180; frame[i + 2] = 225;
            let i2 = ((156 * w + x) * 4) as usize;
            frame[i2] = 70; frame[i2 + 1] = 175; frame[i2 + 2] = 215;
        }
        // Dark body with bright blue text streaks inside rows
        for y in 159..520 {
            for x in 420..820 {
                let i = ((y * w + x) * 4) as usize;
                let is_text = (y % 28 == 10) && x > 490 && x < 750 && ((x / 10) % 2 == 0);
                if is_text {
                    frame[i] = 220; frame[i + 1] = 150; frame[i + 2] = 130;
                } else {
                    frame[i] = 10; frame[i + 1] = 10; frame[i + 2] = 12;
                }
            }
        }
        let tbox = crate::hover_ocr::detect_poe2_tooltip_box_guided(&frame, w, h, Some((620, 560)))
            .expect("detect tooltip with gold header");
        assert!(tbox.x >= 400 && tbox.x <= 424, "got x={}", tbox.x);
        assert!(tbox.y <= 92, "expected upward expansion into gold header, got y={}", tbox.y);
        assert!(tbox.y + tbox.h >= 515, "expected full bottom body, got bottom={}", tbox.y + tbox.h);
        assert_eq!(tbox.inferred_rarity, "Rare");
    }

    #[cfg(windows)]
    #[test]
    fn test_real_screenshot_ocr_if_provided() {
        let Ok(path) = std::env::var("POE2_REAL_SHOT_BGRA") else {
            return;
        };
        let bytes = std::fs::read(&path).expect("read bgra");
        let w = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let h = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let mut bgra = bytes[8..].to_vec();
        let cx: u32 = std::env::var("POE2_SHOT_CX")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or((w * 68) / 100);
        let cy: u32 = std::env::var("POE2_SHOT_CY")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or((h * 68) / 100);
        // Simulate masking out the overlay window if POE2_MASK_OVERLAY=x0,y0,x1,y1
        if let Ok(ms) = std::env::var("POE2_MASK_OVERLAY") {
            let ns: Vec<i32> = ms.split(',').filter_map(|p| p.parse().ok()).collect();
            if ns.len() == 4 {
                crate::hover_ocr::mask_rect_in_bgra(
                    &mut bgra,
                    0,
                    0,
                    w,
                    h,
                    WorkRect { left: ns[0], top: ns[1], right: ns[2], bottom: ns[3] },
                );
            }
        }
        let tbl = TemplateTable::from_bytes(EMBEDDED_PASTE_BIN).expect("decode templates");
        let res = crate::hover_ocr::ocr_tooltip_from_bgra_patch(&tbl, &bgra, w, h, Some((cx, cy)));
        let (tbox, lines, recon) = res.expect("detect & ocr real screenshot");
        println!("REAL SHOT BOX: {:?} (cursor=({},{}))", tbox, cx, cy);
        println!("OCR LINES ({}):", lines.len());
        for l in &lines {
            println!("  | {}", l);
        }
        let text = recon.expect("reconstruct real screenshot item");
        println!("RECONSTRUCTED:\n{}", text);
        let parsed = parse_clipboard_item(&tbl, &text);
        println!(
            "PARSED: name='{}' base='{}' class='{}' rarity={:?} dps={:?}",
            parsed.name,
            parsed.base_name,
            parsed.item_class,
            parsed.rarity,
            parsed.weapon_data.as_ref().map(|d| d.total_dps)
        );
        let expected_dps: f64 = std::env::var("POE2_SHOT_EXPECT_DPS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(41.25);
        assert_eq!(parsed.base_name, "Forge Maul");
        assert_eq!(parsed.item_class, "Two Hand Maces");
        let dps = parsed.weapon_data.as_ref().expect("weapon dps").total_dps;
        assert!(
            (dps - expected_dps).abs() < 1.5,
            "got dps {} expected {}",
            dps,
            expected_dps
        );
    }

    #[test]
    fn test_hover_ocr_reconciles_obscured_quality_and_elemental_damage() {
        let (tbl, _meta, _pools, _econ, _prof) = load_test_fixtures();

        // Case A: Quality line obscured by town label, Physical Damage: 39-53 still visible -> infer +12% Quality -> 70.76 DPS
        let missing_qual = vec![
            "DAMNATION KNELL".to_string(),
            "FORGE MAUL".to_string(),
            "TWO HAND MACE".to_string(),
            "PHYSICAL DAMAGE: 39-53".to_string(),
            "ELEMENTAL DAMAGE: 4-5, 8-13".to_string(),
            "CRITICAL HIT CHANCE: 5.00%".to_string(),
            "ATTACKS PER SECOND: 1.16".to_string(),
            "58% INCREASED PHYSICAL DAMAGE".to_string(),
            "ADDS 4 TO 5 FIRE DAMAGE".to_string(),
            "ADDS 8 TO 13 COLD DAMAGE".to_string(),
            "5% INCREASED ATTACK SPEED".to_string(),
        ];
        let r1 = reconstruct_ocr_item_text(&tbl, &missing_qual, "Rare").unwrap();
        let p1 = parse_clipboard_item(&tbl, &r1);
        assert_eq!(p1.quality, 12);
        assert!((p1.weapon_data.as_ref().unwrap().total_dps - 70.76).abs() < 0.6);

        // Case B: Adds 4 to 5 Fire Damage obscured by translucent background art, Elemental Damage: 4-5, 8-13 visible -> 70.76 DPS
        let missing_fire = vec![
            "DAMNATION KNELL".to_string(),
            "FORGE MAUL".to_string(),
            "TWO HAND MACE".to_string(),
            "QUALITY: +12%".to_string(),
            "PHYSICAL DAMAGE: 39-53".to_string(),
            "ELEMENTAL DAMAGE: 4-5, 8-13".to_string(),
            "CRITICAL HIT CHANCE: 5.00%".to_string(),
            "ATTACKS PER SECOND: 1.16".to_string(),
            "58% INCREASED PHYSICAL DAMAGE".to_string(),
            "ADDS 8 TO 13 COLD DAMAGE".to_string(),
            "5% INCREASED ATTACK SPEED".to_string(),
        ];
        let r2 = reconstruct_ocr_item_text(&tbl, &missing_fire, "Rare").unwrap();
        let mut p2 = parse_clipboard_item(&tbl, &r2);
        crate::hover_ocr::reconcile_ocr_header_stats(&tbl, &r2, &mut p2);
        assert!((p2.weapon_data.as_ref().unwrap().total_dps - 70.76).abs() < 0.6);

        // Case C: Base name, Quality, AND 58% increased Physical Damage ALL clipped/missed on hover,
        // only Two Hand Mace + tooltip Damage/APS headers visible -> MUST STILL compute exact 70.76 DPS
        // AND must not leak local weapon mods into global ModDB (zero hover-to-hover jitter!).
        let clipped_hover = vec![
            "DAMNATION KNELL".to_string(),
            "TWO HAND MACE".to_string(),
            "PHYSICAL DAMAGE: 39-53".to_string(),
            "ELEMENTAL DAMAGE: 4-5, 8-13".to_string(),
            "CRITICAL HIT CHANCE: 5.00%".to_string(),
            "ATTACKS PER SECOND: 1.16".to_string(),
            "ADDS 8 TO 13 COLD DAMAGE".to_string(),
            "5% INCREASED ATTACK SPEED".to_string(),
        ];
        let r3 = reconstruct_ocr_item_text(&tbl, &clipped_hover, "Rare").unwrap();
        let mut p3 = parse_clipboard_item(&tbl, &r3);
        crate::hover_ocr::reconcile_ocr_header_stats(&tbl, &r3, &mut p3);
        assert!(
            (p3.weapon_data.as_ref().unwrap().total_dps - 70.76).abs() < 0.2,
            "expected exact 70.76 DPS even with missing base/phys%/quality, got {:?}",
            p3.weapon_data
        );
        assert!(
            p3.mods.is_empty(),
            "local weapon mods must not leak into global mods when base was missed: {:?}",
            p3.mods
        );
    }

    #[test]
    fn test_weapon_trap_category_and_craft_pools() {
        let (tbl, _meta, pools, _econ, _prof) = load_test_fixtures();

        // Embedded Wave-2 paste_templates.bin must contain PoE2 1.0 templates (5,335)
        assert_eq!(
            tbl.template_count(),
            5335,
            "expected Wave-2 5335 templates, got {}",
            tbl.template_count()
        );

        // PoE2 1.0 Trap weapon from clipboard text
        let clip_trap = "\
Item Class: Traps
Rarity: Rare
Grim Snare
Clamping Trap
--------
Item Level: 75
--------
80% increased Physical Damage
12% increased Attack Speed
";
        let parsed_clip_trap = parse_clipboard_item(&tbl, clip_trap);
        assert_eq!(
            crate::evaluator::infer_trade_category("", &parsed_clip_trap).as_deref(),
            Some("weapon.trap")
        );

        // PoE2 1.0 Trap from PoB2 XML (no Item Class line — relies on base lookup -> item_type == Trap)
        let pob_trap = "\
Rarity: RARE
Grim Snare
Basket Trap
Item Level: 60
Implicits: 1
Grants Skill: Shrapnel Trap
75% increased Physical Damage
";
        let parsed_pob_trap = parse_clipboard_item(&tbl, pob_trap);
        assert_eq!(
            crate::evaluator::infer_trade_category("", &parsed_pob_trap).as_deref(),
            Some("weapon.trap")
        );

        // Negative control: Trapper Hood helmet must classify as armour.helmet, NOT weapon.trap
        let trapper_hood = "\
Rarity: RARE
Shadow Crown
Trapper Hood
Item Level: 75
+70 to maximum Life
";
        let parsed_hood = parse_clipboard_item(&tbl, trapper_hood);
        assert_eq!(
            crate::evaluator::infer_trade_category("", &parsed_hood).as_deref(),
            Some("armour.helmet")
        );

        // Craft pools catalog includes weapon.trap + str_dex_int_armour + str_dex_shield
        assert_eq!(pools.categories.len(), 29, "expected 29 craft pool categories");
        let trap_pool = pools
            .categories
            .get("weapon.trap")
            .expect("weapon.trap craft pool present");
        assert!(!trap_pool.prefix.is_empty(), "weapon.trap prefix pool non-empty");
        assert!(!trap_pool.suffix.is_empty(), "weapon.trap suffix pool non-empty");
    }

    #[test]
    fn test_weapon_set_ii_candidate_slot_resolution_and_weakest_slots() {
        let (tbl, _meta, _pools, _econ, _prof) = load_test_fixtures();

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PathOfBuilding2>
  <Build level="15" className="Warrior" ascendClassName="" mainSocketGroup="1">
    <PlayerStat stat="Life" value="320"/>
    <PlayerStat stat="EnergyShield" value="6"/>
    <PlayerStat stat="FireResist" value="25"/>
    <PlayerStat stat="ColdResist" value="35"/>
    <PlayerStat stat="LightningResist" value="18"/>
  </Build>
  <Items activeItemSet="1">
    <Item id="1">Rarity: RARE
Test Knell
Forge Maul
Item Level: 15
Quality: 12
LevelReq: 11
Implicits: 1
Crushes Enemies on Hit
58% increased Physical Damage
Adds 4 to 5 Fire Damage
Adds 8 to 13 Cold Damage
5% increased Attack Speed
+11 to Strength</Item>
    <Item id="2">Rarity: RARE
Test Hammer
Smithing Hammer
Item Level: 7
Quality: 0
LevelReq: 4
Implicits: 0
46% increased Physical Damage
Adds 1 to 4 Cold Damage
6% increased Attack Speed</Item>
    <Item id="3">Rarity: NORMAL
Painted Tower Shield
Armour: 33
Item Level: 13
Quality: 0
LevelReq: 6
Implicits: 1
Grants Skill: Raise Shield</Item>
    <Item id="4">Rarity: RARE
Test Boots
Mail Sabatons
Item Level: 11
Quality: 0
LevelReq: 6
Implicits: 0
+21 to maximum Life
+9% to Fire Resistance
+9% to Lightning Resistance</Item>
    <ItemSet id="1">
      <Slot name="Weapon 1" itemId="1"/>
      <Slot name="Weapon 1 Swap" itemId="2"/>
      <Slot name="Weapon 2 Swap" itemId="3"/>
      <Slot name="Boots" itemId="4"/>
    </ItemSet>
  </Items>
</PathOfBuilding2>"#;

        let profile = parse_pob_profile(xml, None, "pob", "").expect("parse xml");

        // Weakest Slots includes active Weapon Set II slots when equipped
        let ranked = rank_weakest_slots(&tbl, &profile, None, "Conquerors of Wraeclast", "balanced");
        let w1 = ranked.iter().find(|r| r.slot == "Weapon 1").expect("Weapon 1 ranked");
        let w1_swap = ranked
            .iter()
            .find(|r| r.slot == "Weapon 1 Swap")
            .expect("Weapon 1 Swap ranked");
        let w2_swap = ranked
            .iter()
            .find(|r| r.slot == "Weapon 2 Swap")
            .expect("Weapon 2 Swap ranked");
        assert!(!w1.is_swap);
        assert!(w1_swap.is_swap);
        assert_eq!(w1_swap.display_slot, "Set II Weapon");
        assert!(w2_swap.is_swap);
        assert_eq!(w2_swap.display_slot, "Set II Offhand");

        // 1H Mace candidate: infer_candidate_slots offers Set I + Set II weapons (not Swap Shield);
        // resolve_candidate_slots + evaluate_active_character match Set II Weapon (Weapon 1 Swap)!
        let cand_1h_raw = "\
Item Class: One Hand Maces
Rarity: Rare
Strong Club
Smithing Hammer
--------
Item Level: 15
--------
85% increased Physical Damage
Adds 4 to 8 Fire Damage
10% increased Attack Speed
";
        let cand_1h = parse_clipboard_item(&tbl, cand_1h_raw);
        assert_eq!(
            crate::evaluator::infer_candidate_slots(&cand_1h, &profile.equipped_slots),
            vec!["Weapon 1".to_string(), "Weapon 1 Swap".to_string()]
        );
        let resolved_1h =
            crate::evaluator::resolve_candidate_slots(&tbl, &cand_1h, &profile.equipped_slots);
        assert_eq!(resolved_1h.len(), 1);
        assert_eq!(resolved_1h[0].0.slot, "Weapon 1 Swap");
        let eval_1h =
            evaluate_active_character(&tbl, cand_1h_raw, &cand_1h, &profile, "balanced", "off", false);
        assert_eq!(eval_1h.matched_slot, "Weapon 1 Swap");
        assert!(
            eval_1h.dps_pct > 15.0,
            "expected strong upgrade over Set II hammer, got {}%",
            eval_1h.dps_pct
        );

        // 2H Mace candidate matches Set I Weapon 1 (Forge Maul)
        let cand_2h_raw = "\
Item Class: Two Hand Maces
Rarity: Rare
Weak Maul
Forge Maul
--------
Item Level: 15
--------
20% increased Physical Damage
";
        let cand_2h = parse_clipboard_item(&tbl, cand_2h_raw);
        let eval_2h =
            evaluate_active_character(&tbl, cand_2h_raw, &cand_2h, &profile, "balanced", "off", false);
        assert_eq!(eval_2h.matched_slot, "Weapon 1");
        assert!(
            eval_2h.dps_pct < -20.0,
            "expected downgrade vs Set I Forge Maul, got {}%",
            eval_2h.dps_pct
        );

        // Unrelated weapon (Trap) when neither Set I nor Set II is a Trap defaults to Set I (Weapon 1)
        let cand_trap_raw = "\
Item Class: Traps
Rarity: Rare
Rusty Snare
Clamping Trap
--------
Item Level: 15
--------
40% increased Physical Damage
";
        let cand_trap = parse_clipboard_item(&tbl, cand_trap_raw);
        let resolved_trap =
            crate::evaluator::resolve_candidate_slots(&tbl, &cand_trap, &profile.equipped_slots);
        assert_eq!(resolved_trap.len(), 1);
        assert_eq!(resolved_trap[0].0.slot, "Weapon 1");

        // Shield candidate resolves to Weapon 2 Swap when only Set II has an offhand
        let cand_shield_raw = "\
Item Class: Shields
Rarity: Rare
Oak Wall
Painted Tower Shield
--------
Armour: 60
Item Level: 15
--------
+30 to maximum Life
";
        let cand_shield = parse_clipboard_item(&tbl, cand_shield_raw);
        assert_eq!(
            crate::evaluator::infer_candidate_slots(&cand_shield, &profile.equipped_slots),
            vec!["Weapon 2 Swap".to_string()]
        );
        let eval_shield = evaluate_active_character(
            &tbl,
            cand_shield_raw,
            &cand_shield,
            &profile,
            "balanced",
            "off",
            false,
        );
        assert_eq!(eval_shield.matched_slot, "Weapon 2 Swap");
    }
}
