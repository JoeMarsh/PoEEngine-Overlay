//! Standalone PoE2 filters. Only names from the embedded item catalog enter rules.
use crate::{AppState, PersistedData};
use poe2_paste::{parse_clipboard_item, TemplateTable};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FilterOptions {
    character_id: Option<String>,
    build: Option<Build>,
    similar_rares: bool,
    hide_low_armour: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Build {
    Guide(String),
    Profile(String),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FilterPreview {
    build_bases: BTreeSet<String>,
    character_bases: BTreeSet<String>,
    similar_count: usize,
    skipped: Vec<String>,
    text: String,
    file_stem: String,
}

fn generate(
    table: &TemplateTable,
    data: &PersistedData,
    options: &FilterOptions,
) -> Result<FilterPreview, String> {
    let mut skipped = Vec::new();
    let mut labels = Vec::new();
    let mut character_bases = BTreeSet::new();
    let mut build_bases = BTreeSet::new();
    let mut add_profile = |id: &str, bases: &mut BTreeSet<String>| -> Result<(), String> {
        let p = data
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or("Selected profile is no longer available.")?;
        labels.push(p.name.as_str());
        for eq in &p.equipped_slots {
            if eq.slot.contains("Flask") || eq.slot.contains("Charm") {
                continue;
            }
            let base = table
                .find_base(&eq.base, None, "")
                .or_else(|| {
                    let parsed = parse_clipboard_item(table, &eq.raw);
                    table.find_base(&parsed.base_name, None, &parsed.item_class)
                })
                .or_else(|| table.find_base_in_magic_name(&eq.name, None, ""));
            if let Some(base) = base {
                bases.insert(base.name.clone());
            } else {
                skipped.push(format!("{} / {}", p.name, eq.slot));
            }
        }
        Ok(())
    };
    if let Some(id) = &options.character_id {
        if !matches!(&options.build, Some(Build::Profile(target)) if id == target) {
            add_profile(id, &mut character_bases)?;
        }
    }
    match &options.build {
        Some(Build::Profile(id)) => add_profile(id, &mut build_bases)?,
        Some(Build::Guide(id)) => {
            let guide = data
                .guides
                .iter()
                .find(|g| g.id == *id)
                .ok_or("Selected guide is no longer available.")?;
            labels.push(guide.name.as_str());
            for eq in &guide.gear_slots {
                let base = table
                    .find_base(&eq.base, None, "")
                    .or_else(|| table.find_base_in_magic_name(&eq.name, None, ""));
                if let Some(base) = base {
                    build_bases.insert(base.name.clone());
                } else {
                    skipped.push(format!("{} / {}", guide.name, eq.slot));
                }
            }
        }
        None => {}
    }
    if character_bases.is_empty() && build_bases.is_empty() {
        return Err(
            "No recognized gear bases. Choose a character or build with equipped gear.".into(),
        );
    }
    if options.hide_low_armour && !skipped.is_empty() {
        return Err("Some gear was not recognized. Turn off hiding to preview this filter.".into());
    }

    // PoE stops at the first matching block. Give the target build priority.
    character_bases.retain(|name| !build_bases.contains(name));
    let mut similar = BTreeSet::new();
    if options.similar_rares {
        for name in build_bases.iter().chain(&character_bases) {
            let Some(base) = table.find_base(name, None, "") else {
                continue;
            };
            if !base.is_weapon() && !base.is_armour() {
                continue;
            }
            for other in &table.decoded.bases {
                if other.item_type == base.item_type
                    && other.sub_type == base.sub_type
                    && other.req_level >= base.req_level
                    && !build_bases.contains(&other.name)
                    && !character_bases.contains(&other.name)
                {
                    similar.insert(other.name.clone());
                }
            }
        }
    }

    let mut text = String::from("# PoE Engine - Path of Exile 2\n");
    show_bases(
        &mut text,
        &build_bases,
        "Target build",
        "SetBorderColor 255 199 92\n    SetFontSize 45\n    MinimapIcon 1 Yellow Star",
    );
    show_bases(
        &mut text,
        &character_bases,
        "Character",
        "SetBorderColor 97 218 255\n    SetFontSize 41\n    MinimapIcon 2 Cyan Diamond",
    );
    show_bases(
        &mut text,
        &similar,
        "Similar rares",
        "Rarity Rare\n    SetBorderColor 132 215 145\n    SetFontSize 37",
    );
    if options.hide_low_armour {
        text.push_str(
            r#"
# Other low-level armour in level 65+ areas
Hide
    AreaLevel >= 65
    DropLevel < 55
    Class == "Helmets" "Body Armours" "Gloves" "Boots"
    Rarity <= Magic
    Sockets 0
    Quality 0
"#,
        );
    }
    text.push_str("\n# Leave all other drops visible\nShow\n");

    let mut file_stem = String::from("PoE Engine");
    for label in labels {
        let safe: String = label
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .take(30)
            .collect();
        if !safe.trim().is_empty() {
            file_stem.push_str(" - ");
            file_stem.push_str(safe.trim());
        }
    }
    Ok(FilterPreview {
        build_bases,
        character_bases,
        similar_count: similar.len(),
        skipped,
        text,
        file_stem,
    })
}

fn show_bases(text: &mut String, bases: &BTreeSet<String>, label: &str, rules: &str) {
    if bases.is_empty() {
        return;
    }
    text.push_str(&format!("\n# {label}\n"));
    // Keep multi-value lines short even for large families of weapons.
    for chunk in bases.iter().collect::<Vec<_>>().chunks(12) {
        text.push_str("Show\n    BaseType ==");
        for base in chunk {
            text.push_str(&format!(" \"{base}\""));
        }
        text.push_str(&format!("\n    {rules}\n"));
    }
}

#[tauri::command]
pub(crate) fn preview_loot_filter(
    state: State<'_, AppState>,
    options: FilterOptions,
) -> Result<FilterPreview, String> {
    let data = state.data.read().map_err(|_| "Cannot read saved builds.")?;
    generate(&state.table, &data, &options)
}

fn save_new(dir: &Path, preview: &FilterPreview) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    for n in 1..=999 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = dir.join(format!("{}{suffix}.filter", preview.file_stem));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(e) = file
                    .write_all(preview.text.as_bytes())
                    .and_then(|_| file.sync_all())
                {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Too many copies of this filter",
    ))
}

#[tauri::command]
pub(crate) fn save_loot_filter(
    app: AppHandle,
    state: State<'_, AppState>,
    options: FilterOptions,
    expected_text: String,
) -> Result<PathBuf, String> {
    let preview = preview_loot_filter(state, options)?;
    if preview.text != expected_text {
        return Err("Gear changed. Reopen Loot Filter to refresh the preview.".into());
    }
    let dir = app
        .path()
        .document_dir()
        .map_err(|e| e.to_string())?
        .join("My Games")
        .join("Path of Exile 2");
    save_new(&dir, &preview).map_err(|e| format!("Could not save in {}. {e}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pob_import::{profile_to_target_guide, sample_starter_profile};
    use crate::EMBEDDED_PASTE_BIN;

    fn fixture() -> (TemplateTable, PersistedData, FilterOptions) {
        let table = TemplateTable::from_bytes(EMBEDDED_PASTE_BIN).unwrap();
        let mut p = sample_starter_profile();
        p.name = "Archer".into();
        let mut guide = profile_to_target_guide(&p, &table);
        guide.gear_slots.truncate(2);
        guide.gear_slots[0].base = "Dualstring Bow".into();
        let options = FilterOptions {
            character_id: Some(p.id.clone()),
            build: Some(Build::Guide(guide.id.clone())),
            similar_rares: false,
            hide_low_armour: false,
        };
        let data = PersistedData {
            profiles: vec![p],
            guides: vec![guide],
            ..Default::default()
        };
        (table, data, options)
    }

    #[test]
    fn ui_options_and_preview_use_camel_case_and_raw_gear_fallback() {
        let (table, mut data, _) = fixture();
        let profile = &mut data.profiles[0];
        profile.equipped_slots.truncate(1);
        profile.equipped_slots[0].base.clear();
        let options: FilterOptions = serde_json::from_value(serde_json::json!({
            "characterId": profile.id, "build": {"guide": data.guides[0].id},
            "similarRares": true, "hideLowArmour": false
        }))
        .unwrap();
        let preview = serde_json::to_value(generate(&table, &data, &options).unwrap()).unwrap();
        assert_eq!(preview["characterBases"][0], "Zealot Bow");
        assert_eq!(preview["buildBases"][0], "Dualstring Bow");
        assert!(preview["similarCount"].as_u64().unwrap() > 0);
    }

    #[test]
    fn combined_filter_prioritizes_guide_and_deduplicates_bases() {
        let (table, data, options) = fixture();
        let preview = generate(&table, &data, &options).unwrap();
        assert!(preview.skipped.is_empty(), "{:?}", preview.skipped);
        assert!(preview
            .text
            .contains("BaseType == \"Dualstring Bow\" \"Ruby Ring\""));
        assert!(preview.character_bases.contains("Zealot Bow"));
        assert_eq!(preview.text.matches("\"Ruby Ring\"").count(), 1);
        assert!(preview.text.ends_with("\nShow\n"));
        assert!(!preview.text.contains("Hide"));
    }

    #[test]
    fn each_source_works_alone_including_a_second_saved_profile() {
        let (table, data, mut options) = fixture();
        let id = options.character_id.take().unwrap();
        let guide = generate(&table, &data, &options).unwrap();
        assert!(guide.character_bases.is_empty());
        assert!(!guide.text.contains("Zealot Bow"));
        options.build = Some(Build::Profile(id.clone()));
        let build = generate(&table, &data, &options).unwrap();
        options.character_id = Some(id);
        options.build = None;
        let character = generate(&table, &data, &options).unwrap();
        assert_eq!(character.character_bases, build.build_bases);
        assert!(!character.text.contains("Dualstring Bow"));
    }

    #[test]
    fn similar_rares_and_optional_hide_are_scoped_and_ordered() {
        let (table, data, mut options) = fixture();
        options.character_id = None;
        options.similar_rares = true;
        options.hide_low_armour = true;
        let preview = generate(&table, &data, &options).unwrap();
        let text = preview.text;
        assert!(text.contains("\"Zealot Bow\"") && !text.contains("\"Crude Bow\""));
        assert!(!text.contains("\"Amethyst Ring\""));
        assert_eq!(text.matches("\"Dualstring Bow\"").count(), 1);
        assert!(text.find("Rarity Rare").unwrap() < text.find("\nHide").unwrap());
        assert_eq!(text.matches("\nHide").count(), 1);
        assert!(text.contains("AreaLevel >= 65\n    DropLevel < 55"));
        assert!(text.contains("Rarity <= Magic\n    Sockets 0\n    Quality 0"));
    }

    #[test]
    fn rejects_missing_sources_and_ignores_unknown_data() {
        let (table, mut data, mut options) = fixture();
        options.character_id = None;
        options.build = None;
        assert!(generate(&table, &data, &options).is_err());
        options.build = Some(Build::Guide("deleted".into()));
        assert!(generate(&table, &data, &options).is_err());
        let guide = &mut data.guides[0];
        options.build = Some(Build::Guide(guide.id.clone()));
        guide.gear_slots[0].base = "Unknown\"\nHide\n".into();
        guide.gear_slots[1].base.clear();
        guide.gear_slots[1].name = "Hale Gold Ring of the Drake".into();
        let preview = generate(&table, &data, &options).unwrap();
        assert_eq!(preview.skipped.len(), 1);
        assert!(preview.text.contains("\"Gold Ring\""));
        assert!(!preview.text.contains("Hide"));
        options.hide_low_armour = true;
        assert!(generate(&table, &data, &options).is_err());
        options.hide_low_armour = false;
        data.guides[0].gear_slots.clear();
        assert!(generate(&table, &data, &options).is_err());
    }

    #[test]
    fn save_never_overwrites_or_uses_a_profile_as_a_path() {
        let (table, mut data, mut options) = fixture();
        data.profiles[0].name = "../Archer:\\..\n".into();
        options.build = None;
        let preview = generate(&table, &data, &options).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "overlay-filter-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = save_new(&dir, &preview).unwrap();
        assert_eq!(first, dir.join("PoE Engine - Archer.filter"));
        fs::write(&first, "user edits").unwrap();
        let second = save_new(&dir, &preview).unwrap();
        assert_eq!(fs::read_to_string(&first).unwrap(), "user edits");
        assert_eq!(fs::read_to_string(&second).unwrap(), preview.text);
        fs::remove_file(first).unwrap();
        fs::remove_file(second).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
