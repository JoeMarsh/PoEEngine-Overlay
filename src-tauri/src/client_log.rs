//! Phase 2: Read-only Path of Exile 2 `Client.txt` log watcher.
//!
//! Strictly opens `Client.txt` read-only, seeks to EOF on start, and tails new lines to detect:
//! 1. Character level-ups (`<Name> (<Class>) is now level N`) -> updates active character level.
//! 2. Area / zone transitions (`You have entered <Area>.`) -> classifies Hideout / Campaign /
//!    Early Maps / T15 Juiced / Pinnacle and auto-switches Combat Sim tier when set to `auto`.

use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientGameStatus {
    pub log_path: Option<String>,
    pub watching: bool,
    pub current_area: String,
    pub zone_kind: String,         // hideout | campaign | maps | pinnacle | unknown
    pub auto_sim_tier: String,     // campaign | early | t15 | uber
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
    // Campaign acts (Acts 1-6 / Cruel)
    let campaign_markers = [
        "clearfell",
        "grelwood",
        "red vale",
        "grim tangle",
        "cemetery of the eternals",
        "hunting grounds",
        "freythorn",
        "ogham",
        "vastiri",
        "mawdsley",
        "halani",
        "keth",
        "deshar",
        "dreadnought",
        "sandswept",
        "jungle ruins",
        "chimeral",
        "azan",
        "jiquani",
        "matlan",
        "drowned city",
        "apex of filth",
        "utzaal",
        "aggorat",
        "black chambers",
    ];
    if campaign_markers.iter().any(|m| low.contains(m)) || (char_level > 0 && char_level < 64) {
        return ("campaign", "campaign");
    }

    if char_level > 0 && char_level < 80 {
        ("maps", "early")
    } else {
        ("maps", "t15")
    }
}

/// Parse a single PoE2 `Client.txt` log line into a structured event if relevant.
pub fn parse_client_log_line(line: &str, current_char_level: u16) -> Option<ClientLogEvent> {
    // Strip standard PoE timestamp/prefix up to `] : `
    let msg = line
        .split_once("] : ")
        .map(|(_, r)| r.trim())
        .unwrap_or_else(|| line.trim());

    // 1. Zone entered: "You have entered The Ziggurat Refuge."
    if let Some(rest) = msg.strip_prefix("You have entered ") {
        let area = rest.trim_end_matches('.').trim();
        if !area.is_empty() {
            let (kind, tier) = classify_poe2_area(area, current_char_level);
            return Some(ClientLogEvent::ZoneEntered {
                area: area.to_string(),
                zone_kind: kind,
                suggested_sim_tier: tier,
            });
        }
    }

    // 2. Level up: "CharName (Deadeye) is now level 89"
    if let Some((left, right)) = msg.split_once(" is now level ") {
        let lvl_str = right.trim().trim_end_matches('.');
        if let Ok(level) = lvl_str.parse::<u16>() {
            let (character, class_name) = if let Some((c, rest)) = left.split_once(" (") {
                (c.trim().to_string(), rest.trim_end_matches(')').trim().to_string())
            } else {
                (left.trim().to_string(), String::new())
            };
            if !character.is_empty() {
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

        loop {
            std::thread::sleep(Duration::from_millis(450));
            let (desired, char_lvl) = resolve_path();
            if desired != active_path {
                active_path = desired;
                offset = active_path
                    .as_ref()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .unwrap_or(0);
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
            }
            if len == offset {
                continue;
            }
            if let Ok(mut file) = File::open(path) {
                if file.seek(SeekFrom::Start(offset)).is_ok() {
                    let mut reader = BufReader::new(file);
                    let mut line = String::new();
                    while let Ok(n) = reader.read_line(&mut line) {
                        if n == 0 {
                            break;
                        }
                        offset += n as u64;
                        if let Some(ev) = parse_client_log_line(&line, char_lvl) {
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
