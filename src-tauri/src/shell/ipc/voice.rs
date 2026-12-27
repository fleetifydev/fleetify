//! Voice dictation.

use tauri::Manager;

use crate::shell::desktop_host::TauriHost;
use crate::shell::voice;

// ── Voice dictation ───────────────────────────────────────────────
// Native cpal capture: renderer calls start_recording, then stop_recording, or
// discard_recording to drop what was said; audio never crosses IPC — only the
// final transcript returns.
// The legacy voice_transcribe command is kept for backward compat.

#[tauri::command]
pub fn voice_list_devices() -> serde_json::Value {
    let devs = voice::capture::list_devices();
    serde_json::json!({
        "ok": true,
        "devices": devs.iter().map(|d| serde_json::json!({ "id": &d.id, "name": &d.name, "is_default": d.is_default })).collect::<Vec<_>>()
    })
}

#[tauri::command]
pub async fn voice_start_recording(
    app: tauri::AppHandle,
    device_name: Option<String>,
) -> serde_json::Value {
    // Clone the Arc before any await so State<'_> never crosses an await point.
    let mutex = std::sync::Arc::clone(&app.state::<voice::VoiceCaptureState>().0);
    let mut lock = mutex.lock().await;
    if lock.is_some() {
        return serde_json::json!({ "ok": false, "code": "ALREADY_RECORDING", "error": "A recording is already in progress." });
    }
    match voice::capture::start(device_name.as_deref()) {
        Ok(rec) => {
            *lock = Some(rec);
            serde_json::json!({ "ok": true })
        }
        Err(e) => serde_json::json!({ "ok": false, "code": "CAPTURE_FAILED", "error": e }),
    }
}

#[tauri::command]
pub async fn voice_stop_recording(
    app: tauri::AppHandle,
    engine: String,
    language: String,
    model: String,
    prompt: String,
) -> serde_json::Value {
    // Clone Arc, release lock before await so State<'_> doesn't enter the future.
    let mutex = std::sync::Arc::clone(&app.state::<voice::VoiceCaptureState>().0);
    let rec = mutex.lock().await.take();
    let Some(rec) = rec else {
        return serde_json::json!({ "ok": false, "code": "NOT_RECORDING", "error": "No active recording." });
    };
    let wav = voice::capture::stop_and_encode(rec);
    voice::transcribe_bytes(wav, engine, language, model, prompt).await
}

/// Closes the microphone and throws away what it recorded: nothing is
/// transcribed, so no audio leaves the machine.
#[tauri::command]
pub async fn voice_discard_recording(app: tauri::AppHandle) -> serde_json::Value {
    // Clone Arc, as in voice_stop_recording. The lock also waits for a start
    // that is still opening the device.
    let mutex = std::sync::Arc::clone(&app.state::<voice::VoiceCaptureState>().0);
    let rec = mutex.lock().await.take();
    if let Some(rec) = rec {
        voice::capture::discard(rec);
    }
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn voice_transcribe(
    audio_base64: String,
    engine: String,
    language: String,
    model: String,
    prompt: String,
) -> serde_json::Value {
    voice::transcribe(audio_base64, engine, language, model, prompt).await
}

#[tauri::command]
pub fn voice_set_byok_key(provider: String, key: String) -> serde_json::Value {
    voice::set_byok_key(&provider, &key)
}

#[tauri::command]
pub fn voice_has_byok_key(provider: String) -> serde_json::Value {
    voice::has_byok_key(&provider)
}

/// Async, and off to a blocking thread: listing checks each downloaded
/// model's file, which hashes it the first time.
#[tauri::command]
pub async fn voice_list_models() -> serde_json::Value {
    tokio::task::spawn_blocking(voice::list_models)
        .await
        .unwrap_or_else(|e| serde_json::json!({ "ok": false, "error": e.to_string() }))
}

#[tauri::command]
pub async fn voice_download_model(app: tauri::AppHandle, id: String) -> serde_json::Value {
    // Clone the Arc before any await so State<'_> never crosses an await point.
    let cancel = std::sync::Arc::clone(&app.state::<voice::DownloadCancelState>().0);
    voice::download_model(&TauriHost::new(app), cancel, id).await
}

#[tauri::command]
pub fn voice_cancel_download(app: tauri::AppHandle) -> serde_json::Value {
    voice::cancel_download(&app.state::<voice::DownloadCancelState>())
}
