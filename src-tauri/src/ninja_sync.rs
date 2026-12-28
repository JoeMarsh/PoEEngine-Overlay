//! User-initiated poe.ninja refresh in a dedicated WebView2 window.
use crate::pob_import::{
    decode_with_limit, fetch_pobbin_code, parse_pobbin_id, parse_poeninja_title_chunk,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Url, WebviewWindow};

static ACTIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const CANCELLED: &str = "poe.ninja sync cancelled. Your saved character is unchanged.";

fn destination(input: &str) -> Result<Url, String> {
    let mut url = Url::parse(input).map_err(|_| "Invalid character URL.")?;
    if !matches!(url.host_str(), Some("poe.ninja" | "www.poe.ninja"))
        || !matches!(url.scheme(), "http" | "https")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.path().contains("/character/")
    {
        return Err("Use a poe.ninja character link.".into());
    }
    url.set_scheme("https")
        .map_err(|_| "Invalid character URL.")?;
    Ok(url)
}

#[derive(Default)]
struct Chunks(Vec<Option<String>>);
impl Chunks {
    fn accept(&mut self, title: &str, nonce: &str) -> Option<String> {
        let (index, count, data) = parse_poeninja_title_chunk(title, nonce)?;
        if data.is_empty() || data.len() > 1200 || !data.is_ascii() {
            return None;
        }
        if self.0.is_empty() {
            self.0.resize(count, None);
        }
        if self.0.len() != count {
            return None;
        }
        self.0[index] = Some(data.to_owned());
        if self.0.iter().any(Option::is_none) {
            return None;
        }
        Some(self.0.iter().flatten().map(String::as_str).collect())
    }
}

fn reveal(window: WebviewWindow) {
    // Defer WebView2 commands until the synchronous callback has returned.
    tauri::async_runtime::spawn(async move {
        if !window.is_visible().unwrap_or(true) {
            let _ = window.show();
            let _ = window.emit_to("main", "ninja-attention", ());
        }
    });
}

fn validated(code: &str) -> Result<(), String> {
    use quick_xml::{events::Event, Reader};
    const INVALID: &str = "The export is not a complete PoB2 character.";
    let xml = decode_with_limit(code, 4_000_001)?;
    if xml.len() > 4_000_000 {
        return Err(INVALID.into());
    }
    let mut reader = Reader::from_str(&xml);
    let (mut depth, mut build) = (0usize, false);
    loop {
        let event = reader.read_event().map_err(|_| INVALID)?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                if depth == 0 && (tag.name().as_ref() != "PathOfBuilding2" || build) {
                    return Err(INVALID.into());
                }
                if depth == 1 && tag.name().as_ref() == "Build" {
                    let level = tag
                        .try_get_attribute("level")
                        .map_err(|_| INVALID)?
                        .and_then(|a| a.value.parse::<u16>().ok());
                    if build || !matches!(level, Some(1..=100)) {
                        return Err(INVALID.into());
                    }
                    build = true;
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(INVALID)?,
            Event::Eof if depth == 0 && build => return Ok(()),
            Event::Eof | Event::DocType(_) => return Err(INVALID.into()),
            _ => {}
        }
    }
}

pub(super) async fn capture(
    app: &AppHandle,
    input: &str,
) -> Result<(String, &'static str), String> {
    let _guard = ACTIVE
        .try_lock()
        .map_err(|_| "A poe.ninja sync is already running.")?;
    let url = destination(input)?;
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| "Could not start sync.")?;
    let nonce = format!("{:032x}", u128::from_le_bytes(bytes));
    let params = serde_json::json!({"nonce":nonce,"path":url.path()});
    let script = format!("({})({params});", include_str!("ninja_sync.js"));
    let label = format!(
        "ninja-{}",
        getrandom::u64().map_err(|_| "Could not start sync.")?
    );
    let (tx, mut rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
    let sender = Arc::new(Mutex::new(Some(tx)));
    let on_title = sender.clone();
    let chunks = Mutex::new(Chunks::default());
    let window = tauri::WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::External(url))
        .title("PoE Engine • poe.ninja sync")
        .inner_size(1040.0, 740.0)
        .center()
        .focused(false)
        .visible(false)
        .initialization_script(&script)
        .on_navigation(|url| url.scheme() == "https" || url.as_str() == "about:blank")
        .on_page_load(|win, page| {
            if page.url().scheme() == "https"
                && !matches!(page.url().host_str(), Some("poe.ninja" | "www.poe.ninja"))
            {
                reveal(win.clone());
            }
        })
        .on_document_title_changed(move |win, title| {
            if title == format!("PE_SHOW:{nonce}") {
                reveal(win);
                return;
            }
            if let Some(message) = chunks.lock().unwrap().accept(&title, &nonce) {
                if let Some(tx) = on_title.lock().unwrap().take() {
                    let _ = tx.send(Ok(message));
                }
            }
        })
        .build()
        .map_err(|_| "Could not open the poe.ninja window.")?;
    window.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) {
            if let Some(tx) = sender.lock().unwrap().take() {
                let _ = tx.send(Err(CANCELLED.into()));
            }
        }
    });
    let outcome = tokio::time::timeout(Duration::from_secs(120), async {
        tokio::select! {
            result = &mut rx => result,
            _ = tokio::time::sleep(Duration::from_secs(18)) => {
                reveal(window.clone());
                rx.await
            }
        }
    })
    .await;
    let _ = window.destroy();
    let message = outcome
        .map_err(|_| "poe.ninja timed out. Your saved character is unchanged.")?
        .map_err(|_| CANCELLED)??;
    let (kind, payload) = message.split_once('|').ok_or("Invalid poe.ninja reply.")?;
    let unchanged = |reason: &str| format!("{reason} Your saved character is unchanged.");
    let note = match kind {
        "fresh" => "Refreshed and synced from poe.ninja.",
        "cooldown" => "poe.ninja is on cooldown. Synced the last available export.",
        "snapshot" => "Synced the available export. A new refresh could not be confirmed.",
        "manual" => "Synced the selected export from poe.ninja.",
        "no_output" => return Err(unchanged("The poe.ninja export button did not respond.")),
        "unavailable" => return Err(unchanged("poe.ninja did not provide a PoB2 export.")),
        "invalid" => return Err(unchanged("poe.ninja returned an unreadable PoB2 export.")),
        "ambiguous" => return Err(unchanged("Multiple poe.ninja exports found.")),
        "failed" => return Err(unchanged("poe.ninja could not refresh.")),
        _ => return Err("Invalid poe.ninja response.".into()),
    };
    let code = if let Some(id) = parse_pobbin_id(payload) {
        fetch_pobbin_code(&id).await?
    } else {
        payload.to_owned()
    };
    validated(&code)?;
    Ok((code, note))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_exports_cannot_replace_the_linked_profile() {
        assert!(validated(r#"<PathOfBuilding2><Build level="16"/></PathOfBuilding2>"#).is_ok());
        for bad in [
            r#"<PathOfBuilding2><Build level="16"></PathOfBuilding2>"#,
            r#"<PathOfBuilding2><Build level="0"/></PathOfBuilding2>"#,
            r#"<PathOfBuilding2><Build className="Warrior"/></PathOfBuilding2>"#,
            r#"<PathOfBuilding2><Build level="17"/><Build level="18"/></PathOfBuilding2>"#,
        ] {
            assert!(validated(bad).is_err());
        }
    }
    #[test]
    fn only_character_pages_over_https() {
        assert_eq!(
            destination("http://poe.ninja/poe2/profile/a/l/character/C")
                .unwrap()
                .scheme(),
            "https"
        );
        for bad in [
            "https://poe.ninja.example/character/C",
            "https://poe.ninja/account",
            "https://x@poe.ninja/character/C",
            "https://poe.ninja:8080/character/C",
        ] {
            assert!(destination(bad).is_err());
        }
    }
    #[test]
    fn assemble_only_this_request_and_bound_frames() {
        let mut c = Chunks::default();
        for bad in ["PE_POB:other:0/1:x", "PE_POB:n:0/129:x", "PE_POB:n:2/2:x"] {
            assert_eq!(c.accept(bad, "n"), None);
        }
        assert_eq!(
            c.accept(&format!("PE_POB:n:0/1:{}", "x".repeat(1201)), "n"),
            None
        );
        assert_eq!(c.accept("PE_POB:n:1/2:code", "n"), None);
        assert_eq!(c.accept("PE_POB:n:0/1:wrong", "n"), None);
        assert_eq!(
            c.accept("PE_POB:n:0/2:fresh|", "n").as_deref(),
            Some("fresh|code")
        );
        assert!(validated("<PathOfBuilding2><Build level=\"50\"/>").is_err());
    }
}
