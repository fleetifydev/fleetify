//! Voice dictation backend = transcription dispatch for the renderer's
//! webview capture.
//!
//! The renderer records the mic (getUserMedia + AudioWorklet), encodes a
//! 16 kHz mono WAV, base64s it, and calls `voice_transcribe`. We route to
//! one of four engines:
//! - `auto`: tries broker → byok → local in order; first success wins.
//! - `local`: on-device whisper.cpp (cargo feature `local-whisper`), or
//!   TinyASR where one of its packs was picked (`local-tinyasr`).
//! - `broker`: Fleetify-managed Groq via fleetify.dev — key server-side,
//!   authed with the Fleetify OAuth bearer (zero user setup, quota'd).
//! - `byok`: the user's own Groq / OpenAI key, kept in the OS keychain.
//!
//! Cloud calls go out from HERE (reqwest), never the renderer — so the
//! bearer / API key never crosses IPC and we sidestep webview CORS. Same
//! trust model as `github_link.rs`.

use std::sync::Arc;

use base64::Engine as _;
use serde_json::{json, Value};

use crate::auth;
use crate::events::EventSink;

pub mod capture;

#[cfg(feature = "local-whisper")]
mod engine_local;
#[cfg(feature = "local-tinyasr")]
mod engine_tinyasr;
#[cfg(feature = "local-whisper")]
mod models;
#[cfg(feature = "local-tinyasr")]
mod packs;

/// State the app keeps: one live recording at a time.
/// Wrapped in Arc so IPC commands can clone the Arc before any `.await`,
/// keeping Tauri's State<'_> out of async futures (required for 'static bound).
pub struct VoiceCaptureState(pub Arc<tokio::sync::Mutex<Option<capture::RecordingState>>>);

/// Cancellation flag for an in-progress model download.
/// Set to `true` by `voice_cancel_download`; reset to `false` at the
/// start of each new `voice_download_model` call.
pub struct DownloadCancelState(pub Arc<std::sync::atomic::AtomicBool>);

const LOG_TARGET: &str = "voice";
/// Keychain service for BYOK provider keys (account = provider name).
const BYOK_KEYCHAIN_SVC: &str = "Fleetify-Voice";

fn fail(code: &str, error: &str) -> Value {
    json!({ "ok": false, "code": code, "error": error })
}

/// Whether an engine ran and heard no words, which is no reason to say that
/// none could.
fn heard_nothing(answer: &Value) -> bool {
    answer["code"] == "NO_SPEECH"
}

fn api_base() -> String {
    auth::issuer()
}

fn decode_audio(audio_b64: &str) -> Result<Vec<u8>, Value> {
    base64::engine::general_purpose::STANDARD
        .decode(audio_b64.trim())
        .map_err(|e| fail("BAD_AUDIO", &format!("audio base64 decode: {e}")))
}

/// Dispatch from raw WAV bytes. Called by both the base64 IPC path and
/// the native capture path (`voice_stop_recording`).
pub async fn transcribe_bytes(
    wav: Vec<u8>,
    engine: String,
    language: String,
    model: String,
    prompt: String,
) -> Value {
    if wav.is_empty() {
        return fail("BAD_AUDIO", "empty audio");
    }
    tracing::info!(target: LOG_TARGET, engine = %engine, bytes = wav.len(), "transcribe");
    match engine.as_str() {
        "auto" => transcribe_auto(wav, &language, &model, &prompt).await,
        "local" => transcribe_local(wav, &language, &model).await,
        "broker" => transcribe_broker(wav, &language, &model, &prompt).await,
        "byok" => transcribe_byok(wav, &language, &model, &prompt).await,
        other => fail("BAD_ENGINE", &format!("unknown engine: {other}")),
    }
}

/// Legacy base64 entry point — kept for backward compat with any callers
/// that still send a base64-encoded WAV over IPC.
pub async fn transcribe(
    audio_b64: String,
    engine: String,
    language: String,
    model: String,
    prompt: String,
) -> Value {
    let bytes = match decode_audio(&audio_b64) {
        Ok(b) => b,
        Err(e) => return e,
    };
    transcribe_bytes(bytes, engine, language, model, prompt).await
}

// ── auto (broker → byok → local, first success wins) ─────────────
async fn transcribe_auto(wav: Vec<u8>, language: &str, model: &str, prompt: &str) -> Value {
    // 1. Broker: if a valid Fleetify session exists
    let has_token = auth::get_access_token(false)
        .await
        .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from))
        .is_some();
    // Kept when the broker was tried and failed: if nothing below works either,
    // its failure (unreachable, quota) is the real reason, not "no engine".
    let mut broker_failure: Option<Value> = None;
    if has_token {
        let r = transcribe_broker(wav.clone(), language, model, prompt).await;
        if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            return r;
        }
        // Quota or transient error → try next engine.
        broker_failure = Some(r);
    }

    // 2. BYOK: if any provider key is saved in the keychain
    let has_byok = byok_key("groq").map(|k| !k.is_empty()).unwrap_or(false)
        || byok_key("openai").map(|k| !k.is_empty()).unwrap_or(false);
    if has_byok {
        let r = transcribe_byok(wav.clone(), language, model, prompt).await;
        if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            return r;
        }
    }

    // 3. Local: any downloaded model that knows the language (cfg-gated)
    let r = transcribe_auto_local(wav, language, model).await;
    if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) || heard_nothing(&r) {
        return r;
    }
    broker_failure.unwrap_or(r)
}

#[cfg(feature = "local-whisper")]
async fn transcribe_auto_local(wav: Vec<u8>, language: &str, model: &str) -> Value {
    let r = transcribe_local(wav, language, model).await;
    if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) || heard_nothing(&r) {
        return r;
    }
    fail(
        "NO_ENGINE",
        "No voice engine available. Sign in to Fleetify, add an API key, or download a local model in Settings → Voice.",
    )
}

#[cfg(not(feature = "local-whisper"))]
async fn transcribe_auto_local(_wav: Vec<u8>, _language: &str, _model: &str) -> Value {
    fail(
        "NO_ENGINE",
        "No voice engine available. Sign in to Fleetify or add an API key in Settings → Voice.",
    )
}

// ── local (on-device whisper.cpp, or TinyASR) ─────────────────────
#[cfg(feature = "local-whisper")]
async fn transcribe_local(wav: Vec<u8>, language: &str, model: &str) -> Value {
    let language = language.to_string();
    let model = model.to_string();
    // Inference is blocking + heavy → off the async runtime. So is finding
    // the model: its file is hashed the first time it's used.
    tokio::task::spawn_blocking(move || run_local(&wav, &language, &model))
        .await
        .unwrap_or_else(|e| fail("LOCAL_FAILED", &e.to_string()))
}

#[cfg(feature = "local-whisper")]
fn run_local(wav: &[u8], language: &str, model: &str) -> Value {
    #[cfg(feature = "local-tinyasr")]
    if packs::is_pack(model) {
        if let Some(files) = packs::find(language) {
            return run_tinyasr(&files, wav, language);
        }
    }
    if let Some(model_path) = models::resolve_model_path(model) {
        return local_answer(engine_local::run(&model_path, wav, language));
    }
    #[cfg(feature = "local-tinyasr")]
    {
        if let Some(files) = packs::find(language) {
            return run_tinyasr(&files, wav, language);
        }
        if packs::is_pack(model) && matches!(language, "" | "auto") {
            return fail(
                "NO_LANGUAGE",
                "TinyASR has to know the language. Pick one in Settings → Voice.",
            );
        }
    }
    fail(
        "NO_MODEL",
        "No local Whisper model downloaded. Download one in Settings → Voice.",
    )
}

#[cfg(feature = "local-tinyasr")]
fn run_tinyasr(files: &packs::PackFiles, wav: &[u8], language: &str) -> Value {
    match engine_tinyasr::run(files, wav, language) {
        Ok(out) if out.text.is_empty() => fail(
            "NO_SPEECH",
            "TinyASR heard no words. Try again, or pick a Whisper model in Settings → Voice.",
        ),
        ran => local_answer(ran),
    }
}

#[cfg(feature = "local-whisper")]
fn local_answer(ran: Result<engine_local::LocalOut, String>) -> Value {
    match ran {
        Ok(out) => json!({
            "ok": true,
            "text": out.text,
            "language": out.language,
            "duration_seconds": out.duration_seconds,
            "source": "local",
        }),
        Err(e) => fail("LOCAL_FAILED", &e),
    }
}
#[cfg(not(feature = "local-whisper"))]
async fn transcribe_local(_wav: Vec<u8>, _language: &str, _model: &str) -> Value {
    fail(
        "LOCAL_UNAVAILABLE",
        "This build was compiled without the local Whisper engine. Use the managed cloud (broker) or your own key (BYOK).",
    )
}

// ── broker (Fleetify-managed Groq via fleetify.dev) ───────────────
async fn transcribe_broker(wav: Vec<u8>, language: &str, model: &str, prompt: &str) -> Value {
    let bearer = auth::get_access_token(false)
        .await
        .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from));
    let Some(bearer) = bearer else {
        return fail(
            "NO_TOKEN",
            "Sign in to Fleetify to use cloud voice — or switch to your own key in Settings → Voice.",
        );
    };

    // Capture the byte length before `wav` is moved into the multipart part.
    let audio_bytes = wav.len();
    let part = match reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
    {
        Ok(p) => p,
        Err(e) => return fail("ERROR", &e.to_string()),
    };
    let mut form = reqwest::multipart::Form::new().part("audio", part);
    if !language.is_empty() && language != "auto" {
        form = form.text("language", language.to_string());
    }
    if !model.is_empty() {
        form = form.text("model", model.to_string());
    }
    if !prompt.is_empty() {
        form = form.text("prompt", prompt.to_string());
    }

    let url = format!("{}/api/integrations/voice/transcribe", api_base());
    tracing::info!(
        target: LOG_TARGET,
        engine = "broker",
        url = %url,
        language = %language,
        model = %model,
        audio_bytes,
        "broker request →"
    );
    match fleetify_core::tls::http_client()
        .post(&url)
        .bearer_auth(&bearer)
        .multipart(form)
        .send()
        .await
    {
        Ok(r) => {
            let status = r.status().as_u16();
            if status == 429 {
                tracing::warn!(target: LOG_TARGET, status, "broker ← quota exceeded");
                return fail(
                    "QUOTA_EXCEEDED",
                    "Daily managed-transcription quota reached. Use the local engine or your own key.",
                );
            }
            if !(200..=299).contains(&status) {
                let body = r.text().await.unwrap_or_default();
                tracing::warn!(
                    target: LOG_TARGET,
                    status,
                    body = %body.chars().take(200).collect::<String>(),
                    "broker ← error"
                );
                return fail(
                    "BROKER_FAILED",
                    &format!(
                        "broker {status}: {}",
                        body.chars().take(200).collect::<String>()
                    ),
                );
            }
            let j: Value = r.json().await.unwrap_or_else(|_| json!({}));
            let text = j
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let lang = j
                .get("language")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let dur = j
                .get("duration_seconds")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            tracing::info!(
                target: LOG_TARGET,
                status,
                language = lang,
                duration_s = dur,
                text_chars = text.len(),
                "broker ← ok"
            );
            json!({
                "ok": true,
                "text": text,
                "language": j.get("language").cloned().unwrap_or(Value::Null),
                "duration_seconds": dur,
                "source": "broker",
            })
        }
        Err(e) => {
            tracing::error!(target: LOG_TARGET, error = %e, "broker ← unreachable");
            fail(
                "BROKER_UNREACHABLE",
                &format!(
                    "Could not reach Fleetify cloud voice at {}: {e}",
                    api_base()
                ),
            )
        }
    }
}

// ── byok (user's own Groq / OpenAI key) ───────────────────────────
async fn transcribe_byok(wav: Vec<u8>, language: &str, model: &str, prompt: &str) -> Value {
    // Model prefix selects the provider: `gpt-*` → OpenAI, else Groq.
    let (provider, endpoint, default_model) = if model.starts_with("gpt-") {
        (
            "openai",
            "https://api.openai.com/v1/audio/transcriptions",
            "gpt-4o-transcribe",
        )
    } else {
        (
            "groq",
            "https://api.groq.com/openai/v1/audio/transcriptions",
            "whisper-large-v3-turbo",
        )
    };
    let key = match byok_key(provider) {
        Some(k) if !k.is_empty() => k,
        _ => {
            return fail(
                "NO_KEY",
                &format!("No {provider} API key set. Add one in Settings → Voice."),
            )
        }
    };
    let use_model = if model.is_empty() {
        default_model.to_string()
    } else {
        model.to_string()
    };

    let part = match reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
    {
        Ok(p) => p,
        Err(e) => return fail("ERROR", &e.to_string()),
    };
    let mut form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("model", use_model)
        .text("response_format", "verbose_json");
    if !language.is_empty() && language != "auto" {
        form = form.text("language", language.to_string());
    }
    if !prompt.is_empty() {
        form = form.text("prompt", prompt.to_string());
    }

    match fleetify_core::tls::http_client()
        .post(endpoint)
        .bearer_auth(&key)
        .multipart(form)
        .send()
        .await
    {
        Ok(r) => {
            let status = r.status().as_u16();
            if !(200..=299).contains(&status) {
                let body = r.text().await.unwrap_or_default();
                return fail(
                    "BYOK_FAILED",
                    &format!(
                        "{provider} {status}: {}",
                        body.chars().take(200).collect::<String>()
                    ),
                );
            }
            let j: Value = r.json().await.unwrap_or_else(|_| json!({}));
            json!({
                "ok": true,
                "text": j.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                "language": j.get("language").cloned().unwrap_or(Value::Null),
                "duration_seconds": j.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0),
                "source": "byok",
            })
        }
        Err(e) => fail("BYOK_FAILED", &e.to_string()),
    }
}

// ── BYOK key storage (OS keychain — never crosses to the renderer) ─
fn byok_entry(provider: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(BYOK_KEYCHAIN_SVC, provider)
}
fn byok_key(provider: &str) -> Option<String> {
    byok_entry(provider)
        .ok()
        .and_then(|e| e.get_password().ok())
}
/// Store (or clear, when `key` is empty) a provider's BYOK key.
pub fn set_byok_key(provider: &str, key: &str) -> Value {
    let Ok(entry) = byok_entry(provider) else {
        return fail("KEYCHAIN", "keychain unavailable");
    };
    let r = if key.is_empty() {
        entry.delete_credential().map(|_| ())
    } else {
        entry.set_password(key)
    };
    match r {
        Ok(_) => json!({ "ok": true }),
        Err(e) => fail("KEYCHAIN", &e.to_string()),
    }
}
/// Whether a provider key is present (the key itself never leaves Rust).
pub fn has_byok_key(provider: &str) -> Value {
    json!({ "ok": true, "present": byok_key(provider).map(|k| !k.is_empty()).unwrap_or(false) })
}

/// Enough of the saved key to know it by, for a window in this process.
pub fn byok_preview(provider: &str) -> Option<String> {
    /// Of a shorter one, that would be too much of it.
    const SHORT: usize = 16;
    let key: Vec<char> = byok_key(provider)?.chars().collect();
    match key.len() {
        0 => None,
        len if len < SHORT => Some("•".repeat(8)),
        len => {
            let (first, last) = (&key[..6], &key[len - 4..]);
            Some(first.iter().chain(&['•'; 4]).chain(last).collect())
        }
    }
}

// ── local model management ────────────────────────────────────────
#[cfg(feature = "local-whisper")]
pub fn list_models() -> Value {
    #[cfg_attr(not(feature = "local-tinyasr"), expect(unused_mut))]
    let mut list = models::list();
    #[cfg(feature = "local-tinyasr")]
    if let Some(models) = list["models"].as_array_mut() {
        models.extend(packs::list());
    }
    list
}
#[cfg(not(feature = "local-whisper"))]
pub fn list_models() -> Value {
    json!({ "ok": true, "supported": false, "models": [] })
}

#[cfg(feature = "local-whisper")]
pub async fn download_model(
    events: &dyn EventSink,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    id: String,
) -> Value {
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    #[cfg(feature = "local-tinyasr")]
    if packs::is_pack(&id) {
        return packs::download(events, &id, cancel).await;
    }
    models::download(events, id, cancel).await
}
#[cfg(not(feature = "local-whisper"))]
pub async fn download_model(
    _events: &dyn EventSink,
    _cancel: Arc<std::sync::atomic::AtomicBool>,
    _id: String,
) -> Value {
    fail(
        "LOCAL_UNAVAILABLE",
        "Local Whisper engine not built in this binary.",
    )
}

pub fn cancel_download(state: &DownloadCancelState) -> Value {
    state.0.store(true, std::sync::atomic::Ordering::Relaxed);
    json!({ "ok": true })
}
