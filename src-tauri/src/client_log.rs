//! Phase 2: Read-only Path of Exile 2 `Client.txt` log watcher.
//!
//! Reads the last zone from a bounded tail on startup, then follows new lines to detect:
//! 1. Character level-ups (`<Name> (<Class>) is now level N`) -> updates active character level.
//! 2. Area / zone transitions (`You have entered <Area>.`) -> classifies Hideout / Campaign /
//!    Early Maps / T15 Juiced / Pinnacle and auto-switches Combat Sim tier when set to `auto`.
//! 3. New campaign reward messages, interpreted with the current and previous areas.

use crate::campaign_log::CampaignLog;

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientGameStatus {
    pub log_path: Option<String>,
    pub watching: bool,
    pub current_area: String,
    pub zone_kind: String,     // hideout | campaign | maps | pinnacle | unknown
    pub auto_sim_tier: String, // campaign | early | t15 | uber
    pub last_level_up: Option<u16>,
    pub last_character: Option<String>,
}

impl Default for ClientGameStatus {
    fn default() -> Self {
        Self {
            log_path: None,
            watching: false,
            current_area: String::new(),
            zone_kind: "unknown".to_string(),
            auto_sim_tier: "t15".to_string(),
            last_level_up: None,
            last_character: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientLogEvent {
    LevelUp {
        character: String,
        class_name: String,
        level: u16,
    },
    ZoneEntered {
        area: String,
        zone_kind: &'static str,
        suggested_sim_tier: &'static str,
    },
    CampaignReward {
        character: Option<String>,
        objective: &'static str,
    },
}

/// Parse Steam `libraryfolders.vdf` to find every configured Steam library root on any drive.
pub fn parse_steam_library_paths_from_vdf(vdf: &str) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    for line in vdf.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("\"path\"") else {
            continue;
        };
        let rest = rest.trim_start();
        if let Some(after_q) = rest.strip_prefix('"') {
            if let Some(end_q) = after_q.rfind('"') {
                let raw_path = after_q[..end_q].replace("\\\\", "\\");
                if !raw_path.is_empty() {
                    let pb = PathBuf::from(raw_path);
                    if !libs.contains(&pb) {
                        libs.push(pb);
                    }
                }
            }
        }
    }
    libs
}

/// Auto-discover common Windows PoE2 `Client.txt` locations, including all Steam libraries
/// listed in `libraryfolders.vdf` across any drive letter.
pub fn find_client_txt_path(custom_path: Option<&str>) -> Option<PathBuf> {
    if let Some(c) = custom_path.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }

    // 1. Parse Steam libraryfolders.vdf so any drive/folder (C:, D:, F:, G:, etc.) works automatically
    let vdf_candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\libraryfolders.vdf",
        r"C:\Program Files\Steam\steamapps\libraryfolders.vdf",
    ];
    for vdf_path in vdf_candidates {
        if let Ok(content) = std::fs::read_to_string(vdf_path) {
            for lib in parse_steam_library_paths_from_vdf(&content) {
                let candidate = lib
                    .join("steamapps")
                    .join("common")
                    .join("Path of Exile 2")
                    .join("logs")
                    .join("Client.txt");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    // 2. Standalone GGG client & common fallback installs
    let candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Path of Exile 2\logs\Client.txt",
        r"D:\SteamLibrary\steamapps\common\Path of Exile 2\logs\Client.txt",
        r"E:\SteamLibrary\steamapps\common\Path of Exile 2\logs\Client.txt",
        r"F:\SteamLibrary\steamapps\common\Path of Exile 2\logs\Client.txt",
        r"G:\SteamLibrary\steamapps\common\Path of Exile 2\logs\Client.txt",
        r"C:\Program Files (x86)\Grinding Gear Games\Path of Exile 2\logs\Client.txt",
        r"C:\Program Files\Grinding Gear Games\Path of Exile 2\logs\Client.txt",
        r"D:\Games\Path of Exile 2\logs\Client.txt",
        r"F:\Games\Path of Exile 2\logs\Client.txt",
        r"G:\Games\Path of Exile 2\logs\Client.txt",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn campaign_zones() -> &'static HashMap<String, String> {
    #[derive(Deserialize)]
    struct Campaign {
        zones: HashMap<String, String>,
    }
    static ZONES: OnceLock<HashMap<String, String>> = OnceLock::new();
    ZONES.get_or_init(|| {
        serde_json::from_str::<Campaign>(include_str!("../../ui/campaign.json"))
            .expect("invalid campaign catalog")
            .zones
    })
}

/// Classify a PoE2 area name into Hideout / Campaign / Maps / Pinnacle + suggested Combat Sim tier.
pub fn classify_poe2_area(area: &str, char_level: u16) -> (&'static str, &'static str) {
    let low = area.trim().to_ascii_lowercase();
    if low.contains("hideout")
        || low.contains("encampment")
        || low.contains("caravan")
        || low.contains("ziggurat refuge")
        || low.contains("kingsmarch")
        || low.contains("town")
    {
        return ("hideout", if char_level < 65 { "campaign" } else { "t15" });
    }
    // Pinnacle & Uber boss arenas
    if low.contains("burning monolith")
        || low.contains("arbiter")
        || low.contains("simulacrum")
        || low.contains("crux of nothingness")
        || low.contains("twisted domain")
        || low.contains("olroth")
        || low.contains("trialmaster")
        || low.contains("citadel")
        || low.contains("pinnacle")
    {
        return ("pinnacle", "uber");
    }
    let name = low.trim_start_matches("the ").replace('’', "'");
    if campaign_zones()
        .values()
        .any(|zone| zone.trim_start_matches("The ").eq_ignore_ascii_case(&name))
        || (char_level > 0 && char_level < 64)
    {
        return ("campaign", "campaign");
    }

    if char_level > 0 && char_level < 80 {
        ("maps", "early")
    } else {
        ("maps", "t15")
    }
}

pub(crate) fn log_payload(line: &str) -> &str {
    // Tags such as "[Charm] Slot" inside the message are not log headers.
    line.split_once("] ")
        .filter(|(header, _)| header.contains(" Client ") && header.contains('['))
        .map_or(line, |(_, rest)| rest)
        .trim()
}

/// Parse a single PoE2 `Client.txt` log line into a structured event if relevant.
pub fn parse_client_log_line(line: &str, current_char_level: u16) -> Option<ClientLogEvent> {
    let msg = log_payload(line);
    let msg = msg.strip_prefix(": ").unwrap_or(msg);

    // PoE2 emits area IDs even when the localized entry message is absent.
    let area = if let Some(rest) = msg.strip_prefix("Generating level ") {
        let (level, rest) = rest.split_once(" area \"")?;
        level.parse::<u16>().ok()?;
        let (id, _) = rest.split_once('"')?;
        // An unknown ID must also clear the previous zone's objectives.
        let id = if id.starts_with("Sanctum_") {
            "G2_13"
        } else {
            id
        };
        Some(campaign_zones().get(id).map_or(id, String::as_str))
    } else {
        msg.strip_prefix("You have entered ")
            .map(|s| s.trim_end_matches('.').trim())
    };
    if let Some(area) = area.filter(|s| !s.is_empty()) {
        let (kind, tier) = classify_poe2_area(area, current_char_level);
        return Some(ClientLogEvent::ZoneEntered {
            area: area.to_string(),
            zone_kind: kind,
            suggested_sim_tier: tier,
        });
    }

    // 2. Level up: "CharName (Deadeye) is now level 89"
    if let Some((left, right)) = msg.split_once(" is now level ") {
        let lvl_str = right.trim().trim_end_matches('.');
        if let Ok(level) = lvl_str.parse::<u16>() {
            let (character, class_name) = if let Some((c, rest)) = left.split_once(" (") {
                (
                    c.trim().to_string(),
                    rest.trim_end_matches(')').trim().to_string(),
                )
            } else {
                (left.trim().to_string(), String::new())
            };
            if !character.is_empty() && character.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return Some(ClientLogEvent::LevelUp {
                    character,
                    class_name,
                    level,
                });
            }
        }
    }

    None
}

// Seed area and player context only. Never dispatch old level-ups or rewards.
fn last_zone(
    mut file: impl Read + Seek,
    end: u64,
    level: u16,
    campaign: &mut CampaignLog,
) -> Option<ClientLogEvent> {
    let start = end.saturating_sub(256 * 1024);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(end - start).read_to_end(&mut bytes).ok()?;
    let tail = String::from_utf8_lossy(&bytes);
    tail.lines()
        .skip(usize::from(start > 0))
        .filter_map(|line| campaign.parse(line, level))
        .filter(|event| matches!(event, ClientLogEvent::ZoneEntered { .. }))
        .last()
}

/// Read-only tail watcher loop running on a dedicated lightweight thread.
pub fn spawn_client_log_watcher<F, L>(
    resolve_path: L,
    mut on_event: F,
) -> std::thread::JoinHandle<()>
where
    L: Fn() -> (Option<PathBuf>, u16) + Send + 'static,
    F: FnMut(Option<String>, ClientLogEvent) + Send + 'static,
{
    std::thread::spawn(move || {
        let mut active_path: Option<PathBuf> = None;
        let mut offset: u64 = 0;
        let mut campaign = CampaignLog::default();

        loop {
            std::thread::sleep(Duration::from_millis(450));
            let (desired, char_lvl) = resolve_path();
            if desired != active_path {
                campaign = CampaignLog::default();
                active_path = desired;
                offset = active_path
                    .as_ref()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .unwrap_or(0);
                if let Some(path) = &active_path {
                    if let Some(zone) = File::open(path)
                        .ok()
                        .and_then(|file| last_zone(file, offset, char_lvl, &mut campaign))
                    {
                        on_event(Some(path.to_string_lossy().to_string()), zone);
                    }
                }
            }
            let Some(ref path) = active_path else {
                continue;
            };
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            let len = meta.len();
            if len < offset {
                // Log rotated or truncated
                offset = 0;
                campaign = CampaignLog::default();
            }
            if len == offset {
                continue;
            }
            if let Ok(mut file) = File::open(path) {
                if file.seek(SeekFrom::Start(offset)).is_ok() {
                    let mut reader = BufReader::new(file);
                    let mut line = String::new();
                    while let Ok(n) = reader.read_line(&mut line) {
                        if n == 0 || !line.ends_with('\n') {
                            // Retry a partially written line on the next poll.
                            break;
                        }
                        offset += n as u64;
                        if let Some(ev) = campaign.parse(&line, char_lvl) {
                            on_event(Some(path.to_string_lossy().to_string()), ev);
                        }
                        line.clear();
                    }
                }
            }
        }
    })
}

/// Quick helper returning true if `path` looks like a readable Client.txt file.
pub fn is_valid_client_log(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_zones_work_for_overlevelled_and_unimported_builds() {
        for (id, name) in [
            ("G1_15", "Ogham Manor"),
            ("G2_1", "Vastiri Outskirts"),
            ("Sanctum_1_Foyer_1", "Trial of the Sekhemas"),
            ("G3_6_1", "Jiquani's Machinarium"),
            ("G4_4_2", "Halls of the Dead"),
            ("G5_8_2", "Blighted Crypt"),
            ("G6_5", "Oriana's Dream"),
        ] {
            let line = format!("[INFO Client 123] Generating level 16 area \"{id}\" with seed 42");
            let expected = Some(ClientLogEvent::ZoneEntered {
                area: name.into(),
                zone_kind: "campaign",
                suggested_sim_tier: "campaign",
            });
            assert_eq!(parse_client_log_line(&line, 90), expected);
            assert_eq!(
                parse_client_log_line(&format!("You have entered {name}."), 90),
                expected
            );
        }
        assert!(parse_client_log_line("Generating level 2 area \"G1_", 1).is_none());
        assert!(parse_client_log_line(
            "[INFO Client 1] : #Someone: Generating level 2 area \"G1_2\"",
            1
        )
        .is_none());
    }

    #[test]
    fn startup_recovers_only_the_last_area_and_maps_clear_campaign() {
        let log = "You have entered Clearfell.\nGenerating level 15 area \"G1_town\" with seed 1\nOld (Monk) is now level 16\n";
        let area = last_zone(
            std::io::Cursor::new(log),
            log.len() as u64,
            15,
            &mut CampaignLog::default(),
        );
        assert!(
            matches!(area, Some(ClientLogEvent::ZoneEntered { area, .. }) if area == "Clearfell Encampment")
        );
        let map = parse_client_log_line("Generating level 81 area \"MapSavannah\" with seed 1", 90);
        assert!(matches!(
            map,
            Some(ClientLogEvent::ZoneEntered {
                zone_kind: "maps",
                ..
            })
        ));
    }
}
