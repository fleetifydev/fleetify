//! Local Whisper model catalog + downloader. GGML models are pulled from
//! the whisper.cpp Hugging Face repo into `fleetify_home()/models/whisper/`.
//! Download progress streams to the renderer via `voice-model-progress`.
//!
//! whisper.cpp parses a model file inside this process, so only the exact
//! files pinned in [`MODELS`] are used: each is downloaded from one commit
//! of the repo, not from a branch, and its SHA-256 and size are checked
//! before the download is moved into place and again before the file is
//! loaded. A model without a pin is neither downloaded nor loaded.

use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::SystemTime;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::events::EventSink;

/// The Hugging Face repo the models come from.
const REPO: &str = "https://huggingface.co/ggerganov/whisper.cpp";

/// One exact model file: the repo commit it is downloaded from, and the
/// SHA-256 and byte size it must have. All three come from the repo's LFS
/// metadata for that commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pin {
    /// The full 40-character commit id.
    pub(super) revision: &'static str,
    /// Lowercase hex.
    pub(super) sha256: &'static str,
    /// Bytes.
    pub(super) size: u64,
}

#[derive(Debug)]
struct ModelDef {
    id: &'static str,
    name: &'static str,
    file: &'static str,
    /// Shown in the picker. [`Pin::size`] is the checked size.
    size_mb: u32,
    pin: Option<Pin>,
}

/// The repo commit the models are pinned to.
const REVISION: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

// ───────────────────────────────────────────────────────────────────────
// PINNED MODEL FILES. Each pin is the commit id, SHA-256 and byte size of
// that file, copied from the repo's LFS metadata. To refresh them, read
// `huggingface.co/api/models/ggerganov/whisper.cpp/revision/<commit>?blobs=true`
// and take `sha` for the revision, and `siblings[].lfs.sha256` and
// `siblings[].lfs.size` for each file. A model without a pin is neither
// downloaded nor loaded; `release_check_every_model_is_pinned` fails then.
// ───────────────────────────────────────────────────────────────────────
const MODELS: &[ModelDef] = &[
    ModelDef {
        id: "large-v3-turbo",
        name: "Large v3 Turbo — best multilingual",
        file: "ggml-large-v3-turbo.bin",
        size_mb: 1624,
        pin: Some(Pin {
            revision: REVISION,
            sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
            size: 1_624_555_275,
        }),
    },
    ModelDef {
        id: "small",
        name: "Small — faster, good multilingual",
        file: "ggml-small.bin",
        size_mb: 488,
        pin: Some(Pin {
            revision: REVISION,
            sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
            size: 487_601_967,
        }),
    },
    ModelDef {
        id: "base",
        name: "Base — fastest, lowest accuracy",
        file: "ggml-base.bin",
        size_mb: 148,
        pin: Some(Pin {
            revision: REVISION,
            sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
            size: 147_951_465,
        }),
    },
];

/// Why a model can't be downloaded in this build.
const UNPINNED: &str = "This build has no checksum for this model, so it can't be downloaded.";

fn models_dir() -> PathBuf {
    let d = fleetify_core::fleetify_home()
        .join("models")
        .join("whisper");
    let _ = std::fs::create_dir_all(&d);
    d
}
fn def_in(table: &'static [ModelDef], id: &str) -> Option<&'static ModelDef> {
    table.iter().find(|m| m.id == id)
}

/// Where `file` is downloaded from at `pin`'s commit.
fn url_for(pin: &Pin, file: &str) -> String {
    format!("{REPO}/resolve/{}/{file}", pin.revision)
}

/// Lowercase hex of a SHA-256 digest.
fn hex(digest: &[u8]) -> String {
    use std::fmt::Write;
    digest.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Checks a model's bytes against its [`Pin`] as they arrive.
struct Verifier {
    pin: Pin,
    hasher: Sha256,
    received: u64,
}

impl Verifier {
    fn new(pin: Pin) -> Self {
        Self {
            pin,
            hasher: Sha256::new(),
            received: 0,
        }
    }

    /// Take the next bytes. An error once there are more than the pin's size:
    /// the caller stops there instead of reading on.
    fn update(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.received += bytes.len() as u64;
        if self.received > self.pin.size {
            return Err(format!(
                "the model is larger than the expected {} bytes",
                self.pin.size
            ));
        }
        self.hasher.update(bytes);
        Ok(())
    }

    /// Whether what arrived is exactly the pinned file.
    fn finish(self) -> Result<(), String> {
        if self.received != self.pin.size {
            return Err(format!(
                "the model is {} bytes, expected {}",
                self.received, self.pin.size
            ));
        }
        if hex(&self.hasher.finalize()) != self.pin.sha256 {
            return Err("the model's checksum doesn't match".into());
        }
        Ok(())
    }
}

/// Why a model file failed [`verify_file`].
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    /// It isn't the pinned file: another size, or another checksum.
    Mismatch(String),
    /// It couldn't be read.
    Unreadable(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Mismatch(why) | Refused::Unreadable(why) => f.write_str(why),
        }
    }
}

/// Check the file at `path` against `pin`: its size first, then its
/// SHA-256, read in chunks.
fn verify_file(path: &Path, pin: Pin) -> Result<(), Refused> {
    use std::io::Read;
    let unreadable = |e: std::io::Error| Refused::Unreadable(e.to_string());
    let meta = std::fs::metadata(path).map_err(unreadable)?;
    if !meta.is_file() || meta.len() != pin.size {
        return Err(Refused::Mismatch(format!(
            "the model is {} bytes, expected {}",
            meta.len(),
            pin.size
        )));
    }
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut verifier = Verifier::new(pin);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(unreadable)?;
        if n == 0 {
            break;
        }
        verifier.update(&buf[..n]).map_err(Refused::Mismatch)?;
    }
    verifier.finish().map_err(Refused::Mismatch)
}

/// The files that passed [`verify_file`] in this process, with the size and
/// modification time they had then. Hashing a large model takes seconds,
/// and it is loaded for every transcription; an unchanged file isn't hashed
/// again.
static VERIFIED: Mutex<Vec<(PathBuf, u64, SystemTime)>> = Mutex::new(Vec::new());

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn remember_verified(path: &Path) {
    let Some((len, mtime)) = stamp(path) else {
        return;
    };
    let mut seen = VERIFIED.lock().unwrap_or_else(|p| p.into_inner());
    seen.retain(|(p, _, _)| p != path);
    seen.push((path.to_path_buf(), len, mtime));
}

/// [`verify_file`], skipped for a file that passed it in this process and
/// hasn't changed since. A file that isn't the pinned one is removed, so the
/// picker offers to download it again; one that only couldn't be read is
/// left.
pub(super) fn verified(path: &Path, pin: Pin) -> bool {
    let Some((len, mtime)) = stamp(path) else {
        return false;
    };
    {
        let seen = VERIFIED.lock().unwrap_or_else(|p| p.into_inner());
        if seen
            .iter()
            .any(|(p, l, m)| p == path && *l == len && *m == mtime)
        {
            return true;
        }
    }
    match verify_file(path, pin) {
        Ok(()) => {
            remember_verified(path);
            true
        }
        Err(e) => {
            tracing::warn!(target: "voice", model = %path.display(), "model file refused: {e}");
            if matches!(e, Refused::Mismatch(_)) {
                let _ = std::fs::remove_file(path);
            }
            false
        }
    }
}

/// The model file in `dir` to transcribe with: the requested id if it's
/// downloaded and checks out, else any other one that does (best-first),
/// else None. Hashes a file the first time it's asked for in this process,
/// so call it off the async runtime.
fn resolve_model_path_in(dir: &Path, table: &'static [ModelDef], id: &str) -> Option<PathBuf> {
    let candidates = def_in(table, id)
        .into_iter()
        .chain(table.iter().filter(|m| m.id != id));
    for m in candidates {
        let Some(pin) = m.pin else { continue };
        let p = dir.join(m.file);
        if p.exists() && verified(&p, pin) {
            return Some(p);
        }
    }
    None
}

/// [`resolve_model_path_in`] the models folder.
pub fn resolve_model_path(id: &str) -> Option<PathBuf> {
    resolve_model_path_in(&models_dir(), MODELS, id)
}

/// [`list_in`] the models folder.
pub fn list() -> Value {
    list_in(&models_dir(), MODELS)
}

/// The models in `table`, each `downloaded` only when its file in `dir`
/// checks out ([`verified`]). Hashes a file the first time it's seen in this
/// process, so call it off the main thread.
fn list_in(dir: &Path, table: &'static [ModelDef]) -> Value {
    let models: Vec<Value> = table
        .iter()
        .map(|m| {
            json!({
                "id": m.id,
                "name": m.name,
                "size_mb": m.size_mb,
                "downloaded": m.pin.is_some_and(|pin| {
                    let path = dir.join(m.file);
                    path.exists() && verified(&path, pin)
                }),
            })
        })
        .collect();
    json!({ "ok": true, "supported": true, "models": models })
}

/// What a download of `id` from `table` fetches: the model and its pin. An
/// error reply for an unknown model, or one this build has no pin for.
fn download_plan(table: &'static [ModelDef], id: &str) -> Result<(&'static ModelDef, Pin), Value> {
    let Some(m) = def_in(table, id) else {
        return Err(json!({ "ok": false, "code": "BAD_MODEL", "error": "unknown model" }));
    };
    let Some(pin) = m.pin else {
        return Err(json!({ "ok": false, "code": "MODEL_UNPINNED", "error": UNPINNED }));
    };
    Ok((m, pin))
}

pub async fn download(events: &dyn EventSink, id: String, cancel: Arc<AtomicBool>) -> Value {
    let (m, pin) = match download_plan(MODELS, &id) {
        Ok(plan) => plan,
        Err(reply) => return reply,
    };
    let dest = models_dir().join(m.file);
    let progress = |received: u64, total: u64| {
        events.emit(
            "voice-model-progress",
            json!({ "id": id, "received": received, "total": total }),
        );
    };
    let reply = download_to(&url_for(&pin, m.file), &dest, pin, &cancel, progress).await;
    if reply["done"] == true {
        events.emit(
            "voice-model-progress",
            json!({ "id": id, "received": reply["received"], "total": reply["total"], "done": true }),
        );
    } else if reply["code"] == "CANCELLED" {
        events.emit(
            "voice-model-progress",
            json!({ "id": id, "cancelled": true }),
        );
    }
    reply
}

/// Download `url` to `dest`, checked against `pin` on the way and before it
/// is moved into place. A `dest` already there that checks out is kept;
/// one that doesn't is replaced. `progress` gets the bytes received so far
/// and the expected total.
pub(super) async fn download_to(
    url: &str,
    dest: &Path,
    pin: Pin,
    cancel: &AtomicBool,
    progress: impl Fn(u64, u64),
) -> Value {
    if dest.exists() {
        let path = dest.to_path_buf();
        let ok = tokio::task::spawn_blocking(move || verified(&path, pin))
            .await
            .unwrap_or(false);
        if ok {
            return json!({ "ok": true, "already": true });
        }
        let _ = std::fs::remove_file(dest);
    }
    let tmp = dest.with_extension("part");
    let _ = std::fs::remove_file(&tmp);

    let mut resp = match fleetify_core::tls::http_client().get(url).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            return json!({ "ok": false, "code": "DOWNLOAD_FAILED", "error": format!("http {}", r.status()) })
        }
        Err(e) => return json!({ "ok": false, "code": "DOWNLOAD_FAILED", "error": e.to_string() }),
    };
    if let Some(len) = resp.content_length() {
        if len != pin.size {
            return json!({
                "ok": false,
                "code": "CHECKSUM_MISMATCH",
                "error": format!("the model is {len} bytes, expected {}", pin.size),
            });
        }
    }

    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
    {
        Ok(f) => f,
        Err(e) => return json!({ "ok": false, "code": "IO", "error": e.to_string() }),
    };
    let fail = |code: &str, error: String| {
        let _ = std::fs::remove_file(&tmp);
        json!({ "ok": false, "code": code, "error": error })
    };
    use std::io::Write;
    let mut verifier = Verifier::new(pin);
    let mut received: u64 = 0;
    loop {
        // Check cancellation before reading next chunk.
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            return fail("CANCELLED", "Download cancelled".into());
        }
        match resp.chunk().await {
            Ok(Some(bytes)) => {
                if let Err(e) = verifier.update(&bytes) {
                    drop(file);
                    return fail("CHECKSUM_MISMATCH", e);
                }
                if file.write_all(&bytes).is_err() {
                    drop(file);
                    return fail("IO", "write failed".into());
                }
                received += bytes.len() as u64;
                progress(received, pin.size);
            }
            Ok(None) => break,
            Err(e) => {
                drop(file);
                return fail("DOWNLOAD_FAILED", e.to_string());
            }
        }
    }
    if file.sync_all().is_err() {
        drop(file);
        return fail("IO", "write failed".into());
    }
    drop(file);
    if let Err(e) = verifier.finish() {
        return fail("CHECKSUM_MISMATCH", e);
    }
    if std::fs::rename(&tmp, dest).is_err() {
        return fail("IO", "finalize failed".into());
    }
    remember_verified(dest);
    json!({ "ok": true, "received": received, "total": pin.size, "done": true })
}

#[cfg(test)]
mod tests;
