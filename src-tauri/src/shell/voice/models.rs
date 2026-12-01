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
use tauri::{AppHandle, Emitter};

/// The Hugging Face repo the models come from.
const REPO: &str = "https://huggingface.co/ggerganov/whisper.cpp";

/// One exact model file: the repo commit it is downloaded from, and the
/// SHA-256 and byte size it must have. All three come from the repo's LFS
/// metadata for that commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pin {
    /// The full 40-character commit id.
    revision: &'static str,
    /// Lowercase hex.
    sha256: &'static str,
    /// Bytes.
    size: u64,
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
fn verified(path: &Path, pin: Pin) -> bool {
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

pub async fn download(app: AppHandle, id: String, cancel: Arc<AtomicBool>) -> Value {
    let (m, pin) = match download_plan(MODELS, &id) {
        Ok(plan) => plan,
        Err(reply) => return reply,
    };
    let dest = models_dir().join(m.file);
    let progress = |received: u64, total: u64| {
        let _ = app.emit(
            "voice-model-progress",
            json!({ "id": id, "received": received, "total": total }),
        );
    };
    let reply = download_to(&url_for(&pin, m.file), &dest, pin, &cancel, progress).await;
    if reply["done"] == true {
        let _ = app.emit(
            "voice-model-progress",
            json!({ "id": id, "received": reply["received"], "total": reply["total"], "done": true }),
        );
    } else if reply["code"] == "CANCELLED" {
        let _ = app.emit(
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
async fn download_to(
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
mod tests {
    use super::*;

    /// A pin for `bytes`, as if they were a model file.
    fn pin_for(bytes: &[u8]) -> Pin {
        Pin {
            revision: "0123456789abcdef0123456789abcdef01234567",
            sha256: Box::leak(hex(&Sha256::digest(bytes)).into_boxed_str()),
            size: bytes.len() as u64,
        }
    }

    #[test]
    fn the_hex_of_a_digest_is_what_sha256sum_prints() {
        assert_eq!(
            hex(&Sha256::digest(b"hello")),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn the_verifier_accepts_exactly_the_pinned_bytes() {
        let pin = pin_for(b"model bytes");
        let mut v = Verifier::new(pin);
        v.update(b"model ").unwrap();
        v.update(b"bytes").unwrap();
        assert_eq!(v.finish(), Ok(()));
    }

    #[test]
    fn the_verifier_refuses_other_bytes_of_the_same_size() {
        let pin = pin_for(b"model bytes");
        let mut v = Verifier::new(pin);
        v.update(b"MODEL BYTES").unwrap();
        assert!(v.finish().is_err());
    }

    #[test]
    fn the_verifier_refuses_a_short_file() {
        let pin = pin_for(b"model bytes");
        let mut v = Verifier::new(pin);
        v.update(b"model").unwrap();
        assert!(v.finish().is_err());
    }

    #[test]
    fn the_verifier_stops_at_the_first_byte_past_the_size() {
        let pin = pin_for(b"model bytes");
        let mut v = Verifier::new(pin);
        v.update(b"model bytes").unwrap();
        assert!(v.update(b"!").is_err());
    }

    #[test]
    fn a_file_is_checked_by_size_and_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ggml-test.bin");
        let pin = pin_for(b"model bytes");
        std::fs::write(&path, b"model bytes").unwrap();
        assert_eq!(verify_file(&path, pin), Ok(()));
        std::fs::write(&path, b"MODEL BYTES").unwrap();
        assert!(verify_file(&path, pin).is_err());
        std::fs::write(&path, b"model bytes and more").unwrap();
        assert!(verify_file(&path, pin).is_err());
    }

    #[test]
    fn a_model_is_downloaded_from_its_pinned_commit() {
        let pin = pin_for(b"x");
        let url = url_for(&pin, "ggml-base.bin");
        assert_eq!(
            url,
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/0123456789abcdef0123456789abcdef01234567/ggml-base.bin"
        );
        assert!(!url.contains("/resolve/main/"));
    }

    /// A table with a pinned model whose file is `bytes`, and an unpinned one.
    fn test_table(bytes: &[u8]) -> &'static [ModelDef] {
        Box::leak(Box::new([
            ModelDef {
                id: "pinned",
                name: "Pinned",
                file: "ggml-pinned.bin",
                size_mb: 0,
                pin: Some(pin_for(bytes)),
            },
            ModelDef {
                id: "unpinned",
                name: "Unpinned",
                file: "ggml-unpinned.bin",
                size_mb: 0,
                pin: None,
            },
        ]))
    }

    /// A model the table has no pin for is refused before any download, and
    /// a file of it on disk is never handed to whisper.cpp.
    #[test]
    fn an_unpinned_model_is_neither_downloaded_nor_loaded() {
        let table = test_table(b"the real model");
        let dir = tempfile::tempdir().unwrap();
        let reply = download_plan(table, "unpinned").expect_err("unpinned");
        assert_eq!(reply["code"], "MODEL_UNPINNED");
        std::fs::write(dir.path().join("ggml-unpinned.bin"), b"not a checked model").unwrap();
        assert_eq!(resolve_model_path_in(dir.path(), table, "unpinned"), None);
        assert_eq!(
            download_plan(table, "nope").unwrap_err()["code"],
            "BAD_MODEL"
        );
        assert_eq!(
            download_plan(table, "pinned").unwrap().1,
            pin_for(b"the real model")
        );
    }

    /// A pinned model on disk is loaded only when its file checks out.
    #[test]
    fn a_pinned_model_is_loaded_only_when_it_checks_out() {
        let table = test_table(b"the real model");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ggml-pinned.bin");
        std::fs::write(&path, b"THE REAL MODEL").unwrap();
        assert_eq!(resolve_model_path_in(dir.path(), table, "pinned"), None);
        assert!(!path.exists(), "a file that fails its pin is removed");
        std::fs::write(&path, b"the real model").unwrap();
        assert_eq!(
            resolve_model_path_in(dir.path(), table, "pinned"),
            Some(path.clone())
        );
        // Asked for the unpinned one, the pinned one that checks out is used.
        assert_eq!(
            resolve_model_path_in(dir.path(), table, "unpinned"),
            Some(path)
        );
    }

    fn downloaded(list: &Value, id: &str) -> bool {
        list["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap_or_else(|| panic!("{id} isn't listed"))["downloaded"]
            == true
    }

    /// A model shows as downloaded only when its file checks out. One that
    /// fails its pin is removed, so the picker offers to download it again.
    #[test]
    fn a_model_is_listed_as_downloaded_only_when_it_checks_out() {
        let table = test_table(b"the real model");
        let dir = tempfile::tempdir().unwrap();
        let pinned = dir.path().join("ggml-pinned.bin");
        assert!(!downloaded(&list_in(dir.path(), table), "pinned"));

        std::fs::write(&pinned, b"THE REAL MODEL").unwrap();
        assert!(!downloaded(&list_in(dir.path(), table), "pinned"));
        assert!(!pinned.exists(), "a file that fails its pin is removed");

        std::fs::write(&pinned, b"the real model").unwrap();
        assert!(downloaded(&list_in(dir.path(), table), "pinned"));

        // A file of a model without a pin can't be checked: not downloaded.
        std::fs::write(dir.path().join("ggml-unpinned.bin"), b"x").unwrap();
        assert!(!downloaded(&list_in(dir.path(), table), "unpinned"));
    }

    /// Every model in the app's table is pinned to the same commit.
    #[test]
    fn every_model_in_the_table_is_pinned_to_the_revision() {
        for m in MODELS {
            let pin = m.pin.unwrap_or_else(|| panic!("{} has no pin", m.id));
            assert_eq!(pin.revision, REVISION, "{}", m.id);
        }
    }

    /// Every pin in the table is well formed: a full commit id, a SHA-256,
    /// and a size that matches the size the picker shows.
    #[test]
    fn every_pin_in_the_table_is_well_formed() {
        let lower_hex = |s: &str, len: usize| {
            s.len() == len
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        for m in MODELS {
            let Some(pin) = m.pin else { continue };
            assert!(
                lower_hex(pin.revision, 40),
                "{}: revision {}",
                m.id,
                pin.revision
            );
            assert!(lower_hex(pin.sha256, 64), "{}: sha256 {}", m.id, pin.sha256);
            let shown = u64::from(m.size_mb) * 1_000_000;
            assert!(
                pin.size.abs_diff(shown) <= shown / 50,
                "{}: {} bytes doesn't match the {} MB shown",
                m.id,
                pin.size,
                m.size_mb
            );
        }
    }

    /// Fails while any model lacks its pin (see the table).
    #[test]
    fn release_check_every_model_is_pinned() {
        let missing: Vec<&str> = MODELS
            .iter()
            .filter(|m| m.pin.is_none())
            .map(|m| m.id)
            .collect();
        assert!(missing.is_empty(), "models without a pin: {missing:?}");
    }

    /// A local server that answers one request with `body`, and the URL to
    /// ask it at.
    fn serve_once(body: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = sock.read(&mut req);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = sock.write_all(head.as_bytes());
            let _ = sock.write_all(&body);
        });
        format!("http://{addr}/ggml-test.bin")
    }

    #[tokio::test]
    async fn a_download_that_checks_out_is_moved_into_place() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ggml-test.bin");
        let pin = pin_for(b"the real model");
        let url = serve_once(b"the real model".to_vec());

        let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"the real model");
        assert!(!dest.with_extension("part").exists());
    }

    #[tokio::test]
    async fn a_download_that_does_not_check_out_is_thrown_away() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ggml-test.bin");
        let pin = pin_for(b"the real model");
        // Same size, other bytes.
        let url = serve_once(b"THE REAL MODEL".to_vec());

        let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["code"], "CHECKSUM_MISMATCH", "{reply}");
        assert!(!dest.exists());
        assert!(!dest.with_extension("part").exists());
    }

    #[tokio::test]
    async fn a_download_of_another_size_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ggml-test.bin");
        let pin = pin_for(b"the real model");
        let url = serve_once(b"the real model, and then some".to_vec());

        let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

        assert_eq!(reply["code"], "CHECKSUM_MISMATCH", "{reply}");
        assert!(!dest.exists());
        assert!(!dest.with_extension("part").exists());
    }

    /// A file already in place that doesn't check out, from an older build
    /// or a broken download, is replaced rather than reported as there.
    #[tokio::test]
    async fn a_model_on_disk_that_does_not_check_out_is_downloaded_again() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ggml-test.bin");
        std::fs::write(&dest, b"something else").unwrap();
        let pin = pin_for(b"the real model");
        let url = serve_once(b"the real model".to_vec());

        let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

        assert_eq!(reply["ok"], true, "{reply}");
        assert_ne!(reply["already"], true, "{reply}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"the real model");
    }
}
