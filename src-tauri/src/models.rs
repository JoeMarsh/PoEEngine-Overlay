//! Shared data structures for characters, target guides, settings, and the 4-layer verdict system.
//! Profile field names intentionally align with `PoEEngine-Trade` (`pe_trade_builds_v1`) so
//! optional local sync between the browser extension and desktop overlay is lossless.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_LEAGUE: &str = "Conquerors of Wraeclast";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EquippedSlot {
    pub slot: String,
    #[serde(default)]
    pub item_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub label: String,
    pub raw: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildStats {
    #[serde(default = "default_life")]
    pub life: f64,
    #[serde(default)]
    pub energy_shield: f64,
    #[serde(default)]
    pub armour: f64,
    #[serde(default)]
    pub evasion: f64,
    #[serde(default = "default_spirit")]
    pub spirit: f64,
    #[serde(default = "default_mana_regen")]
    pub mana_regen: f64,
    #[serde(default = "default_dps")]
    pub total_dps: f64,
    #[serde(default = "default_crit_chance")]
    pub crit_chance: f64,
    #[serde(default = "default_crit_mult")]
    pub crit_multiplier: f64,
    #[serde(default = "default_base_crit")]
    pub base_crit: f64,
    #[serde(default = "default_res")]
    pub fire_res: f64,
    #[serde(default = "default_res")]
    pub cold_res: f64,
    #[serde(default = "default_res")]
    pub lightning_res: f64,
    #[serde(default)]
    pub chaos_res: f64,
    #[serde(default = "default_one_u8")]
    pub is_attack: u8,
    #[serde(default)]
    pub is_spell: u8,
}

fn default_life() -> f64 { 2500.0 }
fn default_spirit() -> f64 { 100.0 }
fn default_mana_regen() -> f64 { 35.0 }
fn default_dps() -> f64 { 50000.0 }
fn default_crit_chance() -> f64 { 20.0 }
fn default_crit_mult() -> f64 { 2.2 }
fn default_base_crit() -> f64 { 7.0 }
fn default_res() -> f64 { 75.0 }
fn default_one_u8() -> u8 { 1 }

impl Default for BuildStats {
    fn default() -> Self {
        Self {
            life: default_life(),
            energy_shield: 0.0,
            armour: 1500.0,
            evasion: 1000.0,
            spirit: default_spirit(),
            mana_regen: default_mana_regen(),
            total_dps: default_dps(),
            crit_chance: default_crit_chance(),
            crit_multiplier: default_crit_mult(),
            base_crit: default_base_crit(),
            fire_res: 75.0,
            cold_res: 75.0,
            lightning_res: 75.0,
            chaos_res: 0.0,
            is_attack: 1,
            is_spell: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildAttributes {
    pub str: Option<f64>,
    pub dex: Option<f64>,
    pub int: Option<f64>,
    pub req_str: Option<f64>,
    pub req_dex: Option<f64>,
    pub req_int: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildResistances {
    #[serde(default = "default_res")]
    pub fire: f64,
    #[serde(default = "default_res")]
    pub cold: f64,
    #[serde(default = "default_res")]
    pub lightning: f64,
    #[serde(default)]
    pub chaos: f64,
    #[serde(default)]
    pub fire_overcap: f64,
    #[serde(default)]
    pub cold_overcap: f64,
    #[serde(default)]
    pub lightning_overcap: f64,
    #[serde(default)]
    pub chaos_overcap: f64,
}

impl Default for BuildResistances {
    fn default() -> Self {
        Self {
            fire: 75.0,
            cold: 75.0,
            lightning: 75.0,
            chaos: 0.0,
            fire_overcap: 0.0,
            cold_overcap: 0.0,
            lightning_overcap: 0.0,
            chaos_overcap: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildCombatStats {
    pub mana: Option<f64>,
    pub mana_cost: Option<f64>,
    pub speed: Option<f64>,
    pub move_speed_mod: Option<f64>,
    pub life_regen: Option<f64>,
    pub es_recharge: Option<f64>,
    pub block_chance: Option<f64>,
    pub spell_block_chance: Option<f64>,
    pub evade_chance: Option<f64>,
    pub deflect_chance: Option<f64>,
    pub phys_max_hit: Option<f64>,
    pub fire_max_hit: Option<f64>,
    pub cold_max_hit: Option<f64>,
    pub lightning_max_hit: Option<f64>,
    pub chaos_max_hit: Option<f64>,
    pub spirit_unreserved: Option<f64>,
    #[serde(default)]
    pub chaos_immune: bool,
    #[serde(default)]
    pub has_mom: bool,
    #[serde(default)]
    pub blood_magic: bool,
    #[serde(default)]
    pub has_real_mana: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterProfile {
    pub id: String,
    pub name: String,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub ascendancy: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default = "default_level")]
    pub level: u16,
    #[serde(default)]
    pub main_skill: String,
    #[serde(default)]
    pub has_stats: bool,
    #[serde(default)]
    pub pob_code: String,
    /// Checklist IDs explicitly allocated in the imported active passive tree.
    #[serde(default)]
    pub campaign_rewards: Option<Vec<String>>,
    #[serde(default)]
    pub stats: BuildStats,
    #[serde(default)]
    pub attributes: BuildAttributes,
    #[serde(default)]
    pub resistances: BuildResistances,
    #[serde(default)]
    pub combat: BuildCombatStats,
    #[serde(default)]
    pub equipped_slots: Vec<EquippedSlot>,
}

fn default_source() -> String { "pob".to_string() }
fn default_level() -> u16 { 95 }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetGuideSlot {
    pub slot: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub rarity: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub mods: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetGuide {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub ascendancy: String,
    #[serde(default)]
    pub main_skill: String,
    #[serde(default)]
    pub target_level: u16,
    #[serde(default)]
    pub is_attack: bool,
    #[serde(default)]
    pub is_spell: bool,
    #[serde(default)]
    pub is_es_heavy: bool,
    #[serde(default)]
    pub gear_slots: Vec<TargetGuideSlot>,
    #[serde(default)]
    pub early_uniques: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlaySettings {
    #[serde(default = "default_hotkey")]
    pub check_hotkey: String,
    #[serde(default = "default_mouse_hotkey")]
    pub mouse_hotkey: String, // none | Mouse4 | Mouse5
    #[serde(default = "default_mode")]
    pub mode: String, // balanced | dps | hc
    #[serde(default = "default_tier")]
    pub combat_sim_tier: String, // auto | campaign | early | t15 | uber | off
    #[serde(default = "default_league")]
    pub league: String,
    #[serde(default)]
    pub active_guide_id: String,
    #[serde(default = "default_true")]
    pub poe2_focus_only: bool,
    #[serde(default)]
    pub overlay_pinned: bool,
    #[serde(default = "default_true")]
    pub auto_dismiss_on_move: bool,
    #[serde(default = "default_dismiss_px")]
    pub auto_dismiss_distance_px: i32,
    #[serde(default = "default_true")]
    pub check_game_copies: bool,
    #[serde(default = "default_copy_button")]
    pub copy_button: String, // empty = native Ctrl+Alt+C only
    #[serde(default)]
    pub ocr_enabled: bool,
    #[serde(default)]
    pub client_log_path: String,
    #[serde(default = "default_true")]
    pub pob_auto_watch: bool,
    #[serde(default = "default_roll_buffer")]
    pub price_check_roll_buffer_pct: f64,
    #[serde(default = "default_ex_per_div")]
    pub ex_per_divine: f64,
    #[serde(default = "default_chaos_per_div")]
    pub chaos_per_divine: f64,
    #[serde(default)]
    pub trade_sync_enabled: bool,
    #[serde(default = "default_sync_port")]
    pub trade_sync_port: u16,
    #[serde(default)]
    pub trade_sync_token: String,
    #[serde(default)]
    pub pob_builds_dir: String,
}

fn default_hotkey() -> String { String::new() }
fn default_copy_button() -> String { "F3".to_string() }
fn default_mouse_hotkey() -> String { "Mouse4".to_string() }
fn default_mode() -> String { "balanced".to_string() }
fn default_tier() -> String { "auto".to_string() }
fn default_league() -> String { DEFAULT_LEAGUE.to_string() }
fn default_true() -> bool { true }
fn default_dismiss_px() -> i32 { 140 }
fn default_roll_buffer() -> f64 { 0.85 }
fn default_ex_per_div() -> f64 { 150.0 }
fn default_chaos_per_div() -> f64 { 45.0 }
fn default_sync_port() -> u16 { 47821 }

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            check_hotkey: default_hotkey(),
            mouse_hotkey: default_mouse_hotkey(),
            mode: default_mode(),
            combat_sim_tier: default_tier(),
            league: default_league(),
            active_guide_id: String::new(),
            poe2_focus_only: true,
            overlay_pinned: false,
            auto_dismiss_on_move: true,
            auto_dismiss_distance_px: 140,
            check_game_copies: true,
            copy_button: default_copy_button(),
            ocr_enabled: false,
            client_log_path: String::new(),
            pob_auto_watch: true,
            price_check_roll_buffer_pct: 0.85,
            ex_per_divine: 150.0,
            chaos_per_divine: 45.0,
            trade_sync_enabled: false,
            trade_sync_port: 47821,
            trade_sync_token: String::new(),
            pob_builds_dir: String::new(),
        }
    }
}

// =========================================================================
// 4-Layer Verdict Output Types
// =========================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollRangeView {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub roll_pct: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModLineView {
    pub line: String,
    pub source: String,
    pub affix_slot: Option<String>,
    pub affix_name: String,
    pub tier: Option<u8>,
    pub affix_tags: Vec<String>,
    pub roll_ranges: Vec<RollRangeView>,
    pub is_local_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedItemSummary {
    pub item_class: String,
    pub rarity: String,
    pub name: String,
    pub base_name: String,
    pub item_type: String,
    pub category: Option<String>,
    pub item_level: u16,
    pub quality: i32,
    pub sockets: u8,
    pub runes_count: usize,
    pub corrupted: bool,
    pub mirrored: bool,
    pub fractured: bool,
    pub desecrated: bool,
    pub has_advanced_mod_info: bool,
    pub prefix_count: Option<u8>,
    pub suffix_count: Option<u8>,
    pub open_prefixes: Option<u8>,
    pub open_suffixes: Option<u8>,
    pub weapon_dps: Option<f64>,
    pub phys_dps: Option<f64>,
    pub ele_dps: Option<f64>,
    pub armour: Option<f64>,
    pub evasion: Option<f64>,
    pub energy_shield: Option<f64>,
    pub spirit: Option<i32>,
    pub req_level: u16,
    pub req_str: u16,
    pub req_dex: u16,
    pub req_int: u16,
    pub mod_lines: Vec<ModLineView>,
    pub unrecognized_lines: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildBreakerWarning {
    pub severity: String, // high | medium | low
    pub code: String,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CraftPotentialView {
    /// True when quality or runes were evaluated. Open affixes alone are informational.
    #[serde(default)]
    pub modeled: bool,
    #[serde(default)]
    pub item_changes: Vec<String>,
    pub composite_pct: f64,
    pub dps_pct: f64,
    pub ehp_pct: f64,
    pub gain_over_current: f64,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatDeltas {
    pub life: f64,
    pub es: f64,
    pub armour: f64,
    pub evasion: f64,
    pub spirit: f64,
    pub mana_regen: f64,
    pub fire_res: f64,
    pub cold_res: f64,
    pub lightning_res: f64,
    pub chaos_res: f64,
    pub move_speed: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CombatSimDeltaView {
    pub tier_label: String,
    pub tier_full_label: String,
    pub has_real_mana: bool,
    pub map_survival_pct: f64,
    pub d_map_survival_pct: f64,
    pub maps_per_hour: f64,
    pub d_maps_per_hour: f64,
    pub boss_ttk_sec: f64,
    pub d_boss_ttk_sec: f64,
    pub boss_ttk_valid: bool,
    pub base_maps_per_hour: f64,
    pub base_boss_ttk_sec: f64,
    pub base_boss_kill_pct: f64,
    pub boss_kill_pct: f64,
    pub base_mana_uptime_pct: f64,
    pub mana_uptime_pct: f64,
    pub d_mana_uptime_pct: f64,
    pub d_sim_fitness: f64,
    pub warnings: Vec<BuildBreakerWarning>,
    pub elapsed_ms: f64,
}

/// Layer 1: Active character upgrade evaluation + Combat Sim.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveUpgradeVerdict {
    pub build_id: String,
    pub build_name: String,
    pub matched_slot: String,
    pub old_item_name: String,
    pub old_item_base: String,
    pub dps_pct: f64,
    pub ehp_pct: f64,
    pub composite_pct: f64,
    pub weapon_swap_active: bool,
    pub deltas: StatDeltas,
    pub build_breakers: Vec<BuildBreakerWarning>,
    pub craft_potential: Option<CraftPotentialView>,
    pub combat_sim: Option<CombatSimDeltaView>,
    pub needs_exact_pob: bool,
    pub exact_reasons: Vec<String>,
}

/// Layer 2: Saved Alts & Target Guide matches.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AltMatch {
    pub build_id: String,
    pub build_name: String,
    pub ascendancy: String,
    pub matched_slot: String,
    pub composite_pct: f64,
    pub dps_pct: f64,
    pub ehp_pct: f64,
    pub has_high_breaker: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuideMatch {
    pub guide_id: String,
    pub guide_name: String,
    pub status: String, // unique_match | fit | off_weapon
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AltAndGuideVerdict {
    pub best_alt_upgrades: Vec<AltMatch>,
    pub guide_matches: Vec<GuideMatch>,
}

/// Layer 3: Offline Known Meta Build + Stat-Weight Scoring.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaBuildHit {
    pub build_id: String,
    pub build_name: String,
    pub defense_profile: String,
    pub score_100: u8,
    pub matched_stats: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaValueVerdict {
    pub score_100: u8,
    pub do_not_vendor: bool,
    pub tier_label: String, // Jackpot | High Meta Value | Sellable | Niche | Low
    pub summary: String,
    pub top_builds: Vec<MetaBuildHit>,
    pub matched_meta_unique: Option<String>,
    pub top_trade_stat_keys: Vec<String>,
    pub high_tier_mod_count: u8,
}

/// Layer 4: Non-OAuth Price Check + 1-click Trade2 URL.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeModFilterPreview {
    pub stat_id: String,
    pub label: String,
    pub raw_value: f64,
    pub min_value: f64,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceCheckVerdict {
    pub cached_source: Option<String>, // poe.ninja | poe2scout | meta_catalog
    pub cached_chaos: Option<f64>,
    pub cached_divines: Option<f64>,
    pub cached_label: Option<String>,
    pub trade2_url: String,
    pub trade2_summary: String,
    pub auto_selected_filters: Vec<TradeModFilterPreview>,
    pub live_listing_count: Option<u32>,
    pub live_median_label: Option<String>,
    pub live_min_label: Option<String>,
    pub live_sample_prices: Vec<String>,
    pub live_status: String, // ready | loading | fetched | rate_limited | error
    pub live_error: Option<String>,
}

/// Unified 4-Layer Overlay Verdict Card returned in <1 ms locally.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayVerdict {
    #[serde(default)]
    pub pob_metric: Option<String>,
    #[serde(skip)]
    pub comparison_context: String,
    #[serde(skip)]
    pub pob_after: Option<serde_json::Value>,
    pub verdict_code: String, // EQUIP | EQUIP_FIX | CRAFT | KEEP_ALT | KEEP_GUIDE | SELL | VENDOR
    pub verdict_label: String,
    pub verdict_reason: String,
    #[serde(default)]
    pub craft_hint: String,
    #[serde(default)]
    pub check_source: String, // hotkey | ocr | clipboard | manual
    pub raw_item_text: String,
    pub item: ParsedItemSummary,
    pub layer1_active: Option<ActiveUpgradeVerdict>,
    pub layer2_alts_guides: AltAndGuideVerdict,
    pub layer3_meta: MetaValueVerdict,
    pub layer4_price: PriceCheckVerdict,
    pub parse_ms: f64,
    pub total_local_ms: f64,
}

/// Offline `data/meta_builds.json` schema.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MetaCatalog {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub archetypes: Vec<MetaArchetype>,
    #[serde(default)]
    pub meta_uniques: Vec<MetaUniqueEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MetaArchetype {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub ascendancy: String,
    #[serde(default)]
    pub main_skill: String,
    #[serde(default)]
    pub defense_profile: String,
    #[serde(default)]
    pub offense_profile: String,
    #[serde(default)]
    pub weapon_categories: Vec<String>,
    #[serde(default = "default_one_f64")]
    pub popularity_weight: f64,
    #[serde(default)]
    pub stat_weights: BTreeMap<String, f64>,
}

fn default_one_f64() -> f64 { 1.0 }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MetaUniqueEntry {
    pub name: String,
    #[serde(default)]
    pub slot: String,
    #[serde(default)]
    pub est_divines: f64,
    #[serde(default)]
    pub builds: Vec<String>,
}
