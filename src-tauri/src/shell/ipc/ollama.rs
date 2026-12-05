//! Ollama: the server the app talks to, its models, pulls and deletes.

use tauri::{Emitter, Manager};

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::shell::{auth, config};

/// Format the optional Ollama bearer header. Shared by the ollama probe/ps/pull/delete commands.
fn ollama_bearer(key: Option<String>) -> Option<String> {
    key.map(|k| format!("Bearer {k}"))
}

/// Where an Ollama command sends its request, and whether the saved key
/// goes along.
#[derive(Debug, PartialEq)]
struct OllamaTarget {
    base: String,
    send_key: bool,
}

/// The Ollama server for a command: the window's `requested` base, else the
/// `configured` one, else `$OLLAMA_HOST` (`env_host`), else the loopback
/// default (`fleetify_core::resolve_ollama_base_url`). The saved key is for
/// the server the user set up, so it goes only there: a base the window
/// names for one call, on another origin, gets no key.
fn ollama_target(
    requested: Option<&str>,
    configured: Option<&str>,
    env_host: Option<&str>,
) -> OllamaTarget {
    let set_up = fleetify_core::resolve_ollama_base_url(configured, env_host);
    let base = match requested.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => fleetify_core::resolve_ollama_base_url(Some(r), None),
        None => set_up.clone(),
    };
    let send_key = fleetify_core::loopback::same_origin(&base, &set_up);
    OllamaTarget { base, send_key }
}

/// [`ollama_target`] for the window's `requested` base, with the saved base
/// and `$OLLAMA_HOST`.
fn resolve_ollama_target(app: &tauri::AppHandle, requested: Option<&str>) -> OllamaTarget {
    let configured = app
        .path()
        .app_data_dir()
        .ok()
        .map(|d| config::providers_from(&config::load_config_from(&d)))
        .and_then(|p| p.ollama_base_url);
    ollama_target(
        requested,
        configured.as_deref(),
        std::env::var("OLLAMA_HOST").ok().as_deref(),
    )
}

/// The signed-in user's saved Ollama key, when `target` may have it.
async fn ollama_key(target: &OllamaTarget) -> Option<String> {
    if !target.send_key {
        return None;
    }
    let uid = auth::get_user_id().await?;
    crate::shell::providers_link::read_secret("ollama", &uid)
        .ok()
        .flatten()
}

/// Probe an Ollama server for the model catalog. `base_url` falls back to the
/// user's configured value, then `$OLLAMA_HOST`, then the IPv4 loopback
/// default (see `fleetify_core::resolve_ollama_base_url` for why not
/// `localhost`). Returns the model list verbatim so the renderer can drive
/// checkbox state.
#[tauri::command]
pub async fn providers_ollama_probe(
    app: tauri::AppHandle,
    base_url: Option<String>,
) -> serde_json::Value {
    let target = resolve_ollama_target(&app, base_url.as_deref());
    let resolved = target.base.clone();

    // A local daemon is reached with no proxy.
    let client = match fleetify_core::tls::client_builder_for(&resolved)
        .timeout(std::time::Duration::from_secs(2))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return serde_json::json!({ "ok": false, "running": false, "code": "NETWORK", "error": e.to_string(), "base_url": resolved })
        }
    };
    let url = format!("{}/api/tags", resolved.trim_end_matches('/'));
    // Optional saved key — a secured/reverse-proxied daemon needs it; keyless
    // localhost works unchanged (no user or no saved key ⇒ no header).
    let key = ollama_key(&target).await;
    let mut req = client.get(&url);
    if let Some(h) = ollama_bearer(key) {
        req = req.header("Authorization", h);
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<serde_json::Value>().await {
            Ok(body) => {
                let models = body
                    .get("models")
                    .and_then(|m| m.as_array())
                    .cloned()
                    .unwrap_or_default();
                serde_json::json!({ "ok": true, "running": true, "base_url": resolved, "models": models })
            }
            Err(e) => {
                serde_json::json!({ "ok": false, "running": true, "code": "PARSE", "error": e.to_string(), "base_url": resolved })
            }
        },
        Ok(resp) => {
            let status = resp.status();
            // 401/403 (or 407 proxy auth) ⇒ the daemon answered but rejected
            // the request: a secured / reverse-proxied rig that needs an API
            // key, not a network fault. Surface it as AUTH (running: the server
            // IS reachable) so the card can prompt for a key ("Needs API key")
            // instead of a misleading "can't reach the daemon".
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::PROXY_AUTHENTICATION_REQUIRED
            {
                serde_json::json!({ "ok": false, "running": true, "code": "AUTH", "error": format!("HTTP {status}"), "base_url": resolved })
            } else {
                serde_json::json!({ "ok": false, "running": false, "code": "NETWORK", "error": format!("HTTP {status}"), "base_url": resolved })
            }
        }
        Err(e) if e.is_timeout() => {
            serde_json::json!({ "ok": false, "running": false, "code": "TIMEOUT", "error": e.to_string(), "base_url": resolved })
        }
        Err(e) => {
            serde_json::json!({ "ok": false, "running": false, "code": "NETWORK", "error": e.to_string(), "base_url": resolved })
        }
    }
}

/// Pass through the running-model fields from Ollama's `/api/ps` payload.
/// Absent keys serialize as JSON `null`, which the renderer tolerates.
fn ollama_ps_models(body: &serde_json::Value) -> serde_json::Value {
    let models = body
        .get("models")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            serde_json::json!({
                "name": m.get("name"),
                "size": m.get("size"),
                "size_vram": m.get("size_vram"),
                "expires_at": m.get("expires_at"),
                "context_length": m.get("context_length"),
                "details": m.get("details"),
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!(models)
}

/// Per-layer accumulator for `/api/pull` NDJSON progress. Ollama streams one
/// line per layer keyed by `digest`; the percentage is `Σcompleted / Σtotal`
/// recomputed every line, so the denominator grows as new layers begin. Pure
/// (no I/O) — Task 9's streaming loop folds each decoded line through `update`.
#[derive(Default)]
pub struct OllamaPullProgress {
    layers: HashMap<String, (u64, u64)>,
} // digest -> (completed, total)

impl OllamaPullProgress {
    /// Fold one NDJSON line; returns (completed_total, total_total, percent 0..100).
    pub fn update(&mut self, line: &serde_json::Value) -> (u64, u64, f64) {
        if let (Some(d), Some(total)) = (
            line.get("digest").and_then(|d| d.as_str()),
            line.get("total").and_then(|t| t.as_u64()),
        ) {
            let completed = line.get("completed").and_then(|c| c.as_u64()).unwrap_or(0);
            self.layers.insert(d.to_string(), (completed, total));
        }
        let completed: u64 = self.layers.values().map(|(c, _)| *c).sum();
        let total: u64 = self.layers.values().map(|(_, t)| *t).sum();
        let pct = if total > 0 {
            (completed as f64 / total as f64) * 100.0
        } else {
            0.0
        };
        (completed, total, pct)
    }
    pub fn is_done(line: &serde_json::Value) -> bool {
        line.get("status").and_then(|s| s.as_str()) == Some("success")
    }
    pub fn is_error(line: &serde_json::Value) -> Option<String> {
        line.get("error").and_then(|e| e.as_str()).map(String::from)
    }
}

/// List the models Ollama currently holds in memory via `/api/ps`. Mirrors
/// `providers_ollama_probe` (same base resolution, optional saved key, 2s
/// client, error taxonomy) but reads the running set rather than the catalog.
#[tauri::command]
pub async fn providers_ollama_ps(
    app: tauri::AppHandle,
    base_url: Option<String>,
) -> serde_json::Value {
    let target = resolve_ollama_target(&app, base_url.as_deref());
    let resolved = target.base.clone();

    // A local daemon is reached with no proxy.
    let client = match fleetify_core::tls::client_builder_for(&resolved)
        .timeout(std::time::Duration::from_secs(2))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return serde_json::json!({ "ok": false, "running": false, "code": "NETWORK", "error": e.to_string(), "base_url": resolved })
        }
    };
    let url = format!("{}/api/ps", resolved.trim_end_matches('/'));
    // Optional saved key — a secured/reverse-proxied daemon needs it; keyless
    // localhost works unchanged (no user or no saved key ⇒ no header).
    let key = ollama_key(&target).await;
    let mut req = client.get(&url);
    if let Some(h) = ollama_bearer(key) {
        req = req.header("Authorization", h);
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<serde_json::Value>().await {
            Ok(body) => {
                serde_json::json!({ "ok": true, "running": true, "base_url": resolved, "models": ollama_ps_models(&body) })
            }
            Err(e) => {
                serde_json::json!({ "ok": false, "running": true, "code": "PARSE", "error": e.to_string(), "base_url": resolved })
            }
        },
        Ok(resp) => {
            let status = resp.status();
            // 401/403 (or 407 proxy auth) ⇒ the daemon answered but rejected
            // the request: a secured / reverse-proxied rig that needs an API
            // key, not a network fault. Surface it as AUTH (running: the server
            // IS reachable) so the card can prompt for a key ("Needs API key")
            // instead of a misleading "can't reach the daemon".
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::PROXY_AUTHENTICATION_REQUIRED
            {
                serde_json::json!({ "ok": false, "running": true, "code": "AUTH", "error": format!("HTTP {status}"), "base_url": resolved })
            } else {
                serde_json::json!({ "ok": false, "running": false, "code": "NETWORK", "error": format!("HTTP {status}"), "base_url": resolved })
            }
        }
        Err(e) if e.is_timeout() => {
            serde_json::json!({ "ok": false, "running": false, "code": "TIMEOUT", "error": e.to_string(), "base_url": resolved })
        }
        Err(e) => {
            serde_json::json!({ "ok": false, "running": false, "code": "NETWORK", "error": e.to_string(), "base_url": resolved })
        }
    }
}

/// Drain complete `\n`-terminated JSON lines from `buf`, parsing each; leaves
/// any trailing partial line in `buf` for the next chunk. Ollama's `/api/pull`
/// stream is NDJSON and a single TCP chunk can split a line, so the loop must
/// buffer the remainder rather than drop it.
fn drain_ndjson(buf: &mut Vec<u8>) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = buf.drain(..=pos).collect();
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) {
            out.push(v);
        }
    }
    out
}

// Per-model cancel flags for in-flight `/api/pull` streams, keyed by model
// name. `providers_ollama_pull` registers a fresh flag on entry and removes it
// on exit; `providers_ollama_pull_cancel` flips it. Mirrors the `GH_AUTH_CHILD`
// OnceLock<Mutex<…>> global-state slot.
static OLLAMA_PULL_CANCELS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
fn ollama_pull_cancels() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    OLLAMA_PULL_CANCELS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Pull a model from an Ollama server, streaming `/api/pull` NDJSON progress to
/// the renderer via `ollama-pull-progress` events. Base resolution + the
/// optional saved bearer mirror `providers_ollama_probe`. A pull runs for
/// minutes, so the client carries no overall timeout (only a connect cap);
/// `providers_ollama_pull_cancel` aborts it between chunks (Ollama resumes the
/// download on a later retry). Terminal state (`success` / `error`) is conveyed
/// via events — the return value only acknowledges the command landed.
#[tauri::command]
pub async fn providers_ollama_pull(
    app: tauri::AppHandle,
    model: String,
    base_url: Option<String>,
) -> serde_json::Value {
    let target = resolve_ollama_target(&app, base_url.as_deref());
    let resolved = target.base.clone();

    // Register a fresh cancel flag so `providers_ollama_pull_cancel` can abort
    // this stream the instant the user clicks cancel.
    let cancel = Arc::new(AtomicBool::new(false));
    ollama_pull_cancels()
        .lock()
        .unwrap()
        .insert(model.clone(), cancel.clone());

    // Optional saved key — a secured/reverse-proxied daemon needs it; keyless
    // localhost works unchanged (no user or no saved key ⇒ no header).
    let key = ollama_key(&target).await;

    // No overall timeout — pulls take minutes — but cap the initial connect.
    // A local daemon is reached with no proxy.
    let built = fleetify_core::tls::client_builder_for(&resolved)
        .connect_timeout(std::time::Duration::from_secs(4))
        .build();
    let url = format!("{}/api/pull", resolved.trim_end_matches('/'));

    // A single labeled block so every terminal path lands on one cleanup.
    'pull: {
        let client = match built {
            Ok(c) => c,
            Err(e) => {
                let _ = app.emit(
                    "ollama-pull-progress",
                    serde_json::json!({ "model": model, "status": "error", "error": e.to_string() }),
                );
                break 'pull;
            }
        };
        let mut req = client
            .post(&url)
            .json(&serde_json::json!({ "model": model, "stream": true }));
        if let Some(h) = ollama_bearer(key) {
            req = req.header("Authorization", h);
        }
        let mut resp = match req.send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                let _ = app.emit(
                    "ollama-pull-progress",
                    serde_json::json!({ "model": model, "status": "error", "error": format!("HTTP {}", r.status()) }),
                );
                break 'pull;
            }
            Err(e) => {
                let _ = app.emit(
                    "ollama-pull-progress",
                    serde_json::json!({ "model": model, "status": "error", "error": e.to_string() }),
                );
                break 'pull;
            }
        };

        // Fold each decoded NDJSON line through the per-layer accumulator,
        // emitting a progress event per line and a terminal event on
        // success/error. `drain_ndjson` keeps any partial trailing line.
        let mut prog = OllamaPullProgress::default();
        let mut buf: Vec<u8> = Vec::new();
        loop {
            // Honor cancellation before blocking on the next chunk read.
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            match resp.chunk().await {
                Ok(Some(bytes)) => {
                    buf.extend_from_slice(&bytes);
                    for line in drain_ndjson(&mut buf) {
                        if let Some(msg) = OllamaPullProgress::is_error(&line) {
                            let _ = app.emit(
                                "ollama-pull-progress",
                                serde_json::json!({ "model": model, "status": "error", "error": msg }),
                            );
                            break 'pull;
                        }
                        // The final `{"status":"success"}` line is terminal:
                        // emit ONLY the dedicated 100% frame and break. Emitting
                        // the per-line event too would hand the renderer a second
                        // terminal event (with stale completed/total), so it
                        // re-probes twice and never paints the 100% frame.
                        if OllamaPullProgress::is_done(&line) {
                            let _ = app.emit(
                                "ollama-pull-progress",
                                serde_json::json!({ "model": model, "status": "success", "percent": 100 }),
                            );
                            break 'pull;
                        }
                        let (completed, total, percent) = prog.update(&line);
                        let _ = app.emit(
                            "ollama-pull-progress",
                            serde_json::json!({
                                "model": model,
                                "status": line["status"],
                                "completed": completed,
                                "total": total,
                                "percent": percent,
                            }),
                        );
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    let _ = app.emit(
                        "ollama-pull-progress",
                        serde_json::json!({ "model": model, "status": "error", "error": e.to_string() }),
                    );
                    break;
                }
            }
        }
    }

    // Single cleanup point for every exit (success, error, cancel, EOF).
    ollama_pull_cancels().lock().unwrap().remove(&model);
    serde_json::json!({ "ok": true })
}

/// Flip the cancel flag for an in-flight `providers_ollama_pull(model)` so its
/// streaming loop returns between chunks. No-op when no pull is in flight.
#[tauri::command]
pub async fn providers_ollama_pull_cancel(model: String) -> serde_json::Value {
    if let Some(flag) = ollama_pull_cancels().lock().unwrap().get(&model) {
        flag.store(true, Ordering::SeqCst);
    }
    serde_json::json!({ "ok": true })
}

/// Delete a model from an Ollama server via `DELETE /api/delete`. Base
/// resolution + the optional saved bearer mirror `providers_ollama_probe`.
/// Maps the daemon's status into the renderer's `{ ok, code }` taxonomy.
#[tauri::command]
pub async fn providers_ollama_delete(
    app: tauri::AppHandle,
    model: String,
    base_url: Option<String>,
) -> serde_json::Value {
    let target = resolve_ollama_target(&app, base_url.as_deref());
    let resolved = target.base.clone();

    // A local daemon is reached with no proxy.
    let client = match fleetify_core::tls::client_builder_for(&resolved)
        .timeout(std::time::Duration::from_secs(4))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return serde_json::json!({ "ok": false, "code": "NETWORK", "error": e.to_string() })
        }
    };
    let url = format!("{}/api/delete", resolved.trim_end_matches('/'));
    let key = ollama_key(&target).await;
    let mut req = client
        .delete(&url)
        .json(&serde_json::json!({ "model": model }));
    if let Some(h) = ollama_bearer(key) {
        req = req.header("Authorization", h);
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => serde_json::json!({ "ok": true }),
        Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {
            serde_json::json!({ "ok": false, "code": "NOT_FOUND" })
        }
        Ok(resp) => {
            serde_json::json!({ "ok": false, "code": "NETWORK", "error": format!("HTTP {}", resp.status()) })
        }
        Err(e) => serde_json::json!({ "ok": false, "code": "NETWORK", "error": e.to_string() }),
    }
}

#[tauri::command]
pub async fn providers_set_ollama_base_url(
    app: tauri::AppHandle,
    base_url: String,
) -> serde_json::Value {
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "error": "no app data dir" });
    };
    let trimmed = base_url.trim().to_string();
    let base_url = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    };
    let saved = config::update_config(&dir, |cfg| {
        let mut providers = config::providers_from(cfg);
        providers.ollama_base_url = base_url;
        config::providers_set(cfg, &providers);
    });
    if let Err(e) = saved {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn providers_set_ollama_cloud_base_url(
    app: tauri::AppHandle,
    base_url: String,
) -> serde_json::Value {
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "error": "no app data dir" });
    };
    let trimmed = base_url.trim().to_string();
    let base_url = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    };
    let saved = config::update_config(&dir, |cfg| {
        let mut providers = config::providers_from(cfg);
        providers.ollama_cloud_base_url = base_url;
        config::providers_set(cfg, &providers);
    });
    if let Err(e) = saved {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_ollama_key_goes_only_to_the_server_set_up() {
        let t = |requested, configured, env| ollama_target(requested, configured, env);
        // Nothing named: the default, which is what was set up.
        assert_eq!(
            t(None, None, None),
            OllamaTarget {
                base: "http://127.0.0.1:11434".into(),
                send_key: true
            }
        );
        // The saved base, named again by the window or not.
        let lan = Some("http://192.168.1.50:11434");
        assert_eq!(
            t(None, lan, None),
            OllamaTarget {
                base: "http://192.168.1.50:11434".into(),
                send_key: true
            }
        );
        assert!(t(Some("192.168.1.50:11434/"), lan, None).send_key);
        // $OLLAMA_HOST stands in when nothing is saved.
        assert!(t(Some("http://10.0.0.2:11434"), None, Some("10.0.0.2")).send_key);
        // Another server the window names gets no key.
        for other in [
            "http://other.example:11434",
            "http://192.168.1.50:8080",
            "https://192.168.1.50:11434",
        ] {
            let target = t(Some(other), lan, None);
            assert!(!target.send_key, "{other}");
            assert_eq!(target.base, other);
        }
        assert!(!t(Some("http://10.0.0.9:11434"), None, None).send_key);
    }

    #[test]
    fn ollama_auth_header_only_when_key_present() {
        assert_eq!(
            ollama_bearer(Some("k".into())),
            Some("Bearer k".to_string())
        );
        assert_eq!(ollama_bearer(None), None);
    }

    #[test]
    fn extracts_ps_running_models() {
        let body = serde_json::json!({ "models": [
            { "name": "gemma:8b", "size": 100, "size_vram": 90, "expires_at": "2025-10-17T16:47:07Z", "context_length": 4096 }
        ]});
        let v = ollama_ps_models(&body);
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["name"], "gemma:8b");
        assert_eq!(v[0]["size_vram"], 90);
    }

    #[test]
    fn pull_percent_accumulates_per_digest() {
        let mut p = OllamaPullProgress::default();
        // layer A: 50% of 200
        let (_, _, pct) = p.update(&serde_json::json!({"status":"pulling sha-A","digest":"sha-A","total":200,"completed":100}));
        assert!((pct - 50.0).abs() < 0.01);
        // layer B appears: denominator grows to 300, completed 100/300
        let (c, t, pct2) = p.update(&serde_json::json!({"status":"pulling sha-B","digest":"sha-B","total":100,"completed":0}));
        assert_eq!((c, t), (100, 300));
        assert!((pct2 - 33.33).abs() < 0.1);
    }

    #[test]
    fn pull_handles_missing_completed_and_terminal_lines() {
        let mut p = OllamaPullProgress::default();
        p.update(&serde_json::json!({"status":"pulling sha-A","digest":"sha-A","total":200})); // completed absent ⇒ 0
        let (c, _, _) = p.update(&serde_json::json!({"status":"verifying sha256 digest"})); // no bytes ⇒ unchanged
        assert_eq!(c, 0);
        assert!(OllamaPullProgress::is_done(
            &serde_json::json!({"status":"success"})
        ));
        assert_eq!(
            OllamaPullProgress::is_error(&serde_json::json!({"error":"boom"})),
            Some("boom".into())
        );
    }

    #[test]
    fn drain_ndjson_buffers_partial_lines() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"{\"status\":\"a\"}\n{\"sta"); // 1 complete + 1 partial
        let first = drain_ndjson(&mut buf);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0]["status"], "a");
        buf.extend_from_slice(b"tus\":\"b\"}\n"); // completes the 2nd
        let second = drain_ndjson(&mut buf);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0]["status"], "b");
        assert!(buf.is_empty());
    }
}
