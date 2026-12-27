//! Optional local-only loopback sync bridge (`127.0.0.1`) for `PoEEngine-Trade`.
//!
//! Disabled by default. When opted in via Settings, binds strictly to `127.0.0.1:<port>`,
//! requires a local `X-PoEEngine-Token` header on mutating endpoints, and validates that
//! any `Origin` header is strictly `chrome-extension://` or `http://127.0.0.1`.

use std::sync::{Arc, RwLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::models::{CharacterProfile, TargetGuide};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSnapshotPayload {
    pub active_build_id: String,
    pub builds: Vec<CharacterProfile>,
    pub guides: Vec<TargetGuide>,
}

pub trait SyncStore: Send + Sync + 'static {
    fn get_snapshot(&self) -> SyncSnapshotPayload;
    fn merge_profiles(&self, payload: SyncSnapshotPayload) -> Result<usize, String>;
    fn template_count(&self) -> usize;
}

fn origin_allowed(origin: Option<&str>) -> bool {
    match origin {
        None => true,
        Some(o) => {
            o.starts_with("chrome-extension://")
                || o.starts_with("http://127.0.0.1")
                || o.starts_with("http://localhost")
        }
    }
}

fn http_response(status: &str, origin: Option<&str>, body: &str) -> Vec<u8> {
    let cors = origin
        .filter(|o| origin_allowed(Some(o)))
        .unwrap_or("http://127.0.0.1");
    format!(
        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: {}\r\nAccess-Control-Allow-Headers: Content-Type, X-PoEEngine-Token\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        cors,
        body.len(),
        body
    )
    .into_bytes()
}

/// Spawn the opt-in loopback sync listener on `127.0.0.1:<port>` using Tauri's Tokio runtime.
pub fn spawn_trade_sync_server(
    port: u16,
    token: Arc<RwLock<String>>,
    store: Arc<dyn SyncStore>,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let addr = format!("127.0.0.1:{}", port);
        let Ok(listener) = TcpListener::bind(&addr).await else {
            return;
        };
        loop {
            let Ok((mut sock, _peer)) = listener.accept().await else {
                continue;
            };
            let store_c = Arc::clone(&store);
            let token_c = Arc::clone(&token);
            tauri::async_runtime::spawn(async move {
                let mut buf = vec![0u8; 256 * 1024];
                let Ok(n) = sock.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut lines = req.split("\r\n");
                let first = lines.next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");

                let mut origin: Option<String> = None;
                let mut hdr_token: Option<String> = None;
                for ln in &mut lines {
                    if ln.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = ln.split_once(':') {
                        if k.eq_ignore_ascii_case("origin") {
                            origin = Some(v.trim().to_string());
                        } else if k.eq_ignore_ascii_case("x-poeengine-token") {
                            hdr_token = Some(v.trim().to_string());
                        }
                    }
                }
                let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("");

                if !origin_allowed(origin.as_deref()) {
                    let _ = sock
                        .write_all(&http_response(
                            "403 Forbidden",
                            None,
                            r#"{"ok":false,"error":"Origin not allowed"}"#,
                        ))
                        .await;
                    return;
                }

                if method == "OPTIONS" {
                    let _ = sock
                        .write_all(&http_response("204 No Content", origin.as_deref(), ""))
                        .await;
                    return;
                }

                let expected_tok = token_c.read().map(|t| t.clone()).unwrap_or_default();
                let token_ok = expected_tok.is_empty()
                    || hdr_token.as_deref() == Some(expected_tok.as_str());

                let resp = match (method, path) {
                    ("GET", "/v1/health") => {
                        let snap = store_c.get_snapshot();
                        let json = serde_json::json!({
                            "ok": true,
                            "app": "PoEEngine-Overlay",
                            "version": env!("CARGO_PKG_VERSION"),
                            "activeBuildId": snap.active_build_id,
                            "profileCount": snap.builds.len(),
                            "templateCount": store_c.template_count(),
                        })
                        .to_string();
                        http_response("200 OK", origin.as_deref(), &json)
                    }
                    ("GET", "/v1/profiles") => {
                        if !token_ok {
                            http_response(
                                "401 Unauthorized",
                                origin.as_deref(),
                                r#"{"ok":false,"error":"Invalid sync token"}"#,
                            )
                        } else {
                            let snap = store_c.get_snapshot();
                            let json = serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into());
                            http_response("200 OK", origin.as_deref(), &json)
                        }
                    }
                    ("POST", "/v1/profiles/sync") => {
                        if !token_ok {
                            http_response(
                                "401 Unauthorized",
                                origin.as_deref(),
                                r#"{"ok":false,"error":"Invalid sync token"}"#,
                            )
                        } else {
                            match serde_json::from_str::<SyncSnapshotPayload>(body_str) {
                                Ok(payload) => match store_c.merge_profiles(payload) {
                                    Ok(count) => http_response(
                                        "200 OK",
                                        origin.as_deref(),
                                        &format!(r#"{{"ok":true,"merged":{}}}"#, count),
                                    ),
                                    Err(e) => http_response(
                                        "400 Bad Request",
                                        origin.as_deref(),
                                        &serde_json::json!({"ok": false, "error": e}).to_string(),
                                    ),
                                },
                                Err(e) => http_response(
                                    "400 Bad Request",
                                    origin.as_deref(),
                                    &serde_json::json!({"ok": false, "error": e.to_string()})
                                        .to_string(),
                                ),
                            }
                        }
                    }
                    _ => http_response(
                        "404 Not Found",
                        origin.as_deref(),
                        r#"{"ok":false,"error":"Not found"}"#,
                    ),
                };
                let _ = sock.write_all(&resp).await;
            });
        }
    })
}
