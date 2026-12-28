//! Packaged Preview child. No game hooks and no writes to equipped items.
use super::{AppState, CharacterProfile, OverlaySettings, OverlayVerdict, TemplateTable};

pub fn context(p: Option<&CharacterProfile>, settings: &OverlaySettings, tier: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if !enabled() {
        return String::new();
    }
    let mut h = DefaultHasher::new();
    serde_json::to_vec(&(p, settings, tier))
        .unwrap_or_default()
        .hash(&mut h);
    h.finish().to_string()
}

fn refine(
    table: &TemplateTable,
    p: &CharacterProfile,
    v: &mut OverlayVerdict,
    result: &Value,
    mode: &str,
    tier: &str,
) -> Result<(), String> {
    let parsed = super::parse_clipboard_item(table, &v.raw_item_text);
    let (active, metric) = crate::evaluator::pob_upgrade(table, &parsed, p, result, mode, tier)
        .ok_or("Incomplete PoB2 comparison")?;
    v.pob_after = result["changes"]
        .as_array()
        .and_then(|list| list.iter().find(|x| x["slot"] == active.matched_slot))
        .map(|x| x["after"].clone());
    v.layer1_active = Some(active);
    v.pob_metric = Some(metric);
    (v.verdict_code, v.verdict_label, v.verdict_reason) = super::synthesize_verdict(
        &parsed,
        v.layer1_active.as_ref(),
        &v.layer2_alts_guides,
        &v.layer3_meta,
        &v.layer4_price,
    );
    Ok(())
}

pub fn current_tier(s: &OverlaySettings, g: &super::ClientGameStatus) -> String {
    if s.combat_sim_tier == "auto" && g.zone_kind != "unknown" {
        g.auto_sim_tier.clone()
    } else {
        s.combat_sim_tier.clone()
    }
}

use crate::pob_import::{decode_pob_to_xml, parse_pob_profile};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};

pub fn enabled() -> bool {
    std::env::var("POE2_POB_LAB").as_deref() != Ok("0") && worker_path().is_some()
}

fn worker_path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    #[cfg(test)]
    let dir = dir.parent()?;
    let path = dir.join("resources/pob/runtime/pob_worker.exe");
    path.is_file().then_some(path)
}

struct Worker {
    child: Child,
    out: Receiver<String>,
    code: String,
    gear: std::collections::BTreeMap<String, String>,
    used: std::time::Instant,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start() -> Result<Self, String> {
        let mut cmd = Command::new(worker_path().ok_or("Missing PoB2 runtime")?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "Preview unavailable")?;
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, out) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            for line in reader.lines().map_while(Result::ok) {
                if let Some(data) = line.strip_prefix("@pob ") {
                    if tx.send(data.to_owned()).is_err() {
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            out,
            code: String::new(),
            gear: Default::default(),
            used: std::time::Instant::now(),
        })
    }

    fn run(&mut self, code: &str, item: Option<String>) -> Result<Value, String> {
        let mut q = json!({});
        if self.code != code {
            self.code.clear();
            q["xml"] = json!(decode_pob_to_xml(code)?);
        }
        if let Some(text) = item {
            q["item"] = json!(text);
        }
        writeln!(self.child.stdin.as_mut().unwrap(), "{q}").map_err(|_| "Preview stopped")?;
        let line = self
            .out
            .recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| "Preview stopped")?;
        let v: Value = serde_json::from_str(&line).map_err(|_| "Invalid Preview result")?;
        if v["reset"] == true {
            return Err("Preview failed".into());
        }
        if self.code != code && v.get("base").is_some() {
            self.code = code.into();
        }
        Ok(v)
    }
}

#[tauri::command]
pub async fn preview_swap(
    state: tauri::State<'_, AppState>,
    build_id: String,
    updated_at: String,
    item: Option<String>,
) -> Result<Value, String> {
    if !enabled() || item.as_ref().is_some_and(|s| s.len() > 32768) {
        return Err("Preview disabled".into());
    }
    let (profile, mode, tier, mut verdict) = {
        let data = state.data.read().map_err(|_| "Busy")?;
        let p = data
            .profiles
            .iter()
            .find(|p| {
                p.id == build_id
                    && p.id == data.active_build_id
                    && p.updated_at == updated_at
                    && !p.pob_code.is_empty()
            })
            .ok_or("Reimport build")?;
        let tier = current_tier(&data.settings, &state.game_status.read().unwrap());
        let v = if let Some(raw) = &item {
            let v = state
                .last_verdict
                .read()
                .unwrap()
                .clone()
                .ok_or("Check again")?;
            if v.raw_item_text != *raw
                || v.check_source == "ocr"
                || v.comparison_context != context(Some(p), &data.settings, &tier)
            {
                return Err("Check again".into());
            }
            Some(v)
        } else {
            None
        };
        (p.clone(), data.settings.mode.clone(), tier, v)
    };
    let table = state.table.clone();
    let (mut result, verdict) = tauri::async_runtime::spawn_blocking(move || {
        let result = request(&profile, item)?;
        if let Some(v) = &mut verdict {
            let sim_tier = if v
                .layer1_active
                .as_ref()
                .is_some_and(|a| a.combat_sim.is_some())
            {
                &tier
            } else {
                "off"
            };
            refine(&table, &profile, v, &result, &mode, sim_tier)?;
        }
        Ok::<_, String>((result, verdict))
    })
    .await
    .map_err(|_| "Preview unavailable")??;
    if let Some(v) = verdict {
        let data = state.data.read().map_err(|_| "Busy")?;
        let active = data.profiles.iter().find(|p| p.id == data.active_build_id);
        let now = current_tier(&data.settings, &state.game_status.read().unwrap());
        let mut last = state.last_verdict.write().unwrap();
        if context(active, &data.settings, &now) != v.comparison_context
            || !last.as_ref().is_some_and(|l| {
                l.raw_item_text == v.raw_item_text
                    && l.check_source == v.check_source
                    && l.comparison_context == v.comparison_context
                    && l.total_local_ms == v.total_local_ms
            })
        {
            return Err("Check again".into());
        }
        result["verdict"] = json!(v);
        *last = Some(v);
    }
    Ok(result)
}

pub(crate) fn request(profile: &CharacterProfile, item: Option<String>) -> Result<Value, String> {
    static HOST: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();
    static REAPER: std::sync::Once = std::sync::Once::new();
    REAPER.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            if let Some(mut slot) = HOST.get().and_then(|h| h.try_lock().ok()) {
                if slot
                    .as_ref()
                    .is_some_and(|w| w.used.elapsed().as_secs() >= 90)
                {
                    *slot = None;
                }
            }
        });
    });
    let mut lock = HOST
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "Busy")?;
    let code = &profile.pob_code;
    // Local Equip can change the profile without changing the saved export.
    let gear = |p: &crate::models::CharacterProfile| {
        p.equipped_slots
            .iter()
            .map(|s| (s.slot.clone(), s.raw.clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let changed = lock.as_ref().is_none_or(|w| w.code != *code);
    let original = if changed {
        Some(gear(&parse_pob_profile(code, None, "pob", "")?))
    } else {
        None
    };
    let expected = original
        .as_ref()
        .unwrap_or_else(|| &lock.as_ref().unwrap().gear);
    if expected != &gear(profile) {
        return Err("Gear changed · reimport".into());
    }
    if lock.is_none() {
        *lock = Some(Worker::start()?);
    }
    let worker = lock.as_mut().unwrap();
    let result = worker.run(code, item);
    if let Some(gear) = original {
        worker.gear = gear;
    }
    if result.is_err() {
        *lock = None;
    } else {
        lock.as_mut().unwrap().used = std::time::Instant::now();
    }
    let v = result?;
    if let Some(error) = v["error"].as_str() {
        return Err(error.into());
    }
    Ok(v)
}

#[test]
#[ignore = "local Preview benchmark, requires lab/prepare.py"]
fn overlay_bench() {
    use super::*;
    use std::time::Instant;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let xml = std::fs::read_to_string(dir.join("attack.xml")).unwrap();
    let t = Instant::now();
    let profile = parse_pob_profile(&xml, None, "pob", "").unwrap();
    let import = t.elapsed().as_secs_f64() * 1000.;
    let table = TemplateTable::from_bytes(EMBEDDED_PASTE_BIN).unwrap();
    let meta = load_embedded_meta_catalog();
    let ec = EconomyCache::default();
    if std::env::var_os("POB_TEST_SERVER").is_some() {
        let mut settings = OverlaySettings::default();
        settings.trade_sync_enabled = true;
        let store = SyncAdapter {
            data: Arc::new(RwLock::new(PersistedData {
                profiles: vec![profile.clone()],
                active_build_id: profile.id.clone(),
                settings,
                guides: vec![],
                logged_rewards: Default::default(),
            })),
            data_dir: dir,
            template_count: 0,
        };
        tauri::async_runtime::block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            println!("@server {}", listener.local_addr().unwrap().port());
            let channel = tokio::spawn(trade_sync::serve(
                listener,
                Arc::new(RwLock::new("test-only".into())),
                Arc::new(store),
            ));
            tokio::task::spawn_blocking(|| {
                let _ = std::io::stdin().read_line(&mut String::new());
            })
            .await
            .unwrap();
            channel.abort();
        });
        return;
    }
    if std::env::var_os("POB_TEST_PIPE").is_some() {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let q: Value = serde_json::from_str(&line).unwrap();
            let raw = q["item"].as_str().unwrap();
            let v = if q["preview"] == true {
                let mut result = request(&profile, Some(raw.into())).unwrap();
                let mut v = evaluate_four_layers(
                    &table,
                    &meta,
                    &ec,
                    raw,
                    Some(&profile),
                    std::slice::from_ref(&profile),
                    &[],
                    &OverlaySettings::default(),
                    true,
                );
                refine(&table, &profile, &mut v, &result, "balanced", "auto").unwrap();
                result["verdict"] = json!(v);
                result
            } else {
                serde_json::to_value(evaluate_four_layers(
                    &table,
                    &meta,
                    &ec,
                    raw,
                    Some(&profile),
                    std::slice::from_ref(&profile),
                    &[],
                    &OverlaySettings::default(),
                    true,
                ))
                .unwrap()
            };
            println!("@result {v}");
        }
        return;
    }
    // Check scoring and simulations against the independent fresh-calculator fixtures.
    let read = |file: &str| {
        serde_json::from_slice::<Value>(&std::fs::read(dir.join(file)).unwrap()).unwrap()
    };
    let reference = read("reference.json");
    let items = read("items.json");
    for build in ["attack", "spell", "minion"] {
        let xml = std::fs::read_to_string(dir.join(format!("{build}.xml"))).unwrap();
        let p = parse_pob_profile(&xml, None, "pob", "").unwrap();
        for label in [
            "rare", "advanced", "gem", "minion", "dual", "unique", "weapon",
        ] {
            let item = items["cases"][label].as_str().unwrap();
            let raw = &reference[build]["cases"][label];
            let mut v = evaluate_four_layers(
                &table,
                &meta,
                &ec,
                item,
                Some(&p),
                std::slice::from_ref(&p),
                &[],
                &OverlaySettings::default(),
                true,
            );
            refine(&table, &p, &mut v, raw, "balanced", "auto").unwrap();
            let a = v.layer1_active.as_ref().unwrap();
            let selected = raw["changes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["slot"] == a.matched_slot)
                .unwrap();
            let pct = |k: &str| {
                100.0
                    * (selected["after"][k].as_f64().unwrap() / raw["base"][k].as_f64().unwrap()
                        - 1.0)
            };
            assert!(
                (a.composite_pct - 0.65 * pct("FullDPS") - 0.35 * pct("TotalEHP")).abs() < 1e-8
            );
            assert!(a.combat_sim.is_some());
            if (build, label) == ("spell", "gem") || (build, label) == ("minion", "minion") {
                assert!(a.composite_pct > 0.0);
                assert!(v.verdict_code.starts_with("EQUIP"), "{}", v.verdict_code);
            }
            assert!(refine(&table, &p, &mut v, &json!({}), "hc", "off").is_err());
        }
    }
    // A real export edited locally must produce the verified baseline on reload.
    if enabled() {
        let item = items["cases"]["rare"].as_str().unwrap();
        let initial = request(&profile, Some(item.into())).unwrap();
        let (code, _) = crate::local_equip::replace(&profile.pob_code, "Amulet", item).unwrap();
        let updated = parse_pob_profile(&code, None, "pob", "").unwrap();
        let next = request(
            &updated,
            Some(items["cases"]["dual"].as_str().unwrap().into()),
        )
        .unwrap();
        assert_eq!(next["changes"].as_array().unwrap().len(), 2);
        for k in ["FullDPS", "TotalEHP", "Life", "EnergyShield", "FireResist"] {
            assert_eq!(
                initial["changes"][0]["after"][k], next["base"][k],
                "mismatch in {k}"
            );
        }
    }
    let mut samples = vec![];
    let mut last = Value::Null;
    let mut fast = Value::Null;
    for i in 0..101 {
        let raw = format!("Item Class: Amulets\nRarity: Rare\nStorm Torc\nGold Amulet\n--------\n+{} to maximum Life\n+30% to Fire Resistance", 20+i);
        let mut times = vec![];
        for sim in [false, true] {
            let now = Instant::now();
            let v = evaluate_four_layers(
                &table,
                &meta,
                &ec,
                &raw,
                Some(&profile),
                std::slice::from_ref(&profile),
                &[],
                &OverlaySettings::default(),
                sim,
            );
            times.push(now.elapsed().as_secs_f64() * 1000.);
            let serialized = serde_json::to_value(v).unwrap();
            if sim {
                last = serialized;
            } else {
                fast = serialized;
            }
        }
        samples.push(times);
    }
    std::fs::write(
        dir.join("overlay.json"),
        json!({"import":import,"profile":profile,
        "times":samples,"verdict":last,"fast":fast,"settings":OverlaySettings::default()})
        .to_string(),
    )
    .unwrap();
    let mut w = Worker::start().unwrap();
    let v = w
        .run(
            &xml,
            Some(last["rawItemText"].as_str().unwrap().to_string()),
        )
        .unwrap();
    assert!(v["base"]["Life"].as_f64().unwrap() > 0.);
}
