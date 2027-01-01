//! TinyASR's models: a small file for each group of languages, pulled from
//! its Hugging Face repo into `fleetify_home()/models/tinyasr/`. As with
//! Whisper's ([`models`](super::models)), only the exact files pinned here are
//! used: each comes from one commit of the repo, and its SHA-256 and size are
//! checked before it is moved into place and again before it is loaded.
//!
//! A pack writes down one language at a time and doesn't find out which, so
//! the language that was picked decides the pack.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::{json, Value};

use super::models::{download_to, verified, Pin};
use crate::events::EventSink;

/// The Hugging Face repo the packs come from.
const REPO: &str = "https://huggingface.co/TelegramMessenger/TinyASR";

/// The repo commit they are pinned to. To refresh them, read
/// `huggingface.co/api/models/TelegramMessenger/TinyASR/revision/<commit>?blobs=true`
/// and take `siblings[].lfs.sha256` and `siblings[].lfs.size` for each file.
/// The copies in tinyasr's GitHub repo are packed otherwise: their checksums differ.
const REVISION: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";

/// A file of the repo's `models` folder.
struct PackFile {
    name: &'static str,
    pin: Pin,
}

impl PackFile {
    const fn new(name: &'static str, sha256: &'static str, size: u64) -> Self {
        let pin = Pin {
            revision: REVISION,
            sha256,
            size,
        };
        Self { name, pin }
    }

    fn path(&self) -> PathBuf {
        dir().join(self.name)
    }

    fn url(&self) -> String {
        format!("{REPO}/resolve/{}/models/{}", self.pin.revision, self.name)
    }

    /// Whether it is on this computer and checks out. Hashes it the first time
    /// it's asked for in this process.
    fn is_here(&self) -> bool {
        let path = self.path();
        path.exists() && verified(&path, self.pin)
    }
}

struct Pack {
    id: &'static str,
    /// As the app keeps them.
    languages: &'static [&'static str],
    file: PackFile,
}

impl Pack {
    /// Of all that is downloaded for it, as Whisper's sizes are given.
    fn size_mb(&self) -> u64 {
        (self.file.pin.size + VAD.pin.size + 500_000) / 1_000_000
    }
}

/// Tells speech from silence (Silero VAD). Every pack needs it.
const VAD: PackFile = PackFile::new(
    "silero_vad.onnx.gz",
    "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
    1_936_861,
);

/// Only one shows at a time, so the name says what they have in common.
const NAME: &str = "TinyASR — smallest, one language";

/// The packs for the languages that can be picked in Settings → Voice.
const PACKS: &[Pack] = &[
    Pack {
        id: "tinyasr-en-ru-uk",
        languages: &["en", "ru"],
        file: PackFile::new(
            "en-ru-uk.tzf.gz",
            "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
            33_400_935,
        ),
    },
    Pack {
        id: "tinyasr-tr-az",
        languages: &["tr"],
        file: PackFile::new(
            "tr-az.tzf.gz",
            "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78",
            31_313_496,
        ),
    },
    Pack {
        id: "tinyasr-fr-de",
        languages: &["de", "fr"],
        file: PackFile::new(
            "fr-de.tzf.gz",
            "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226",
            32_274_593,
        ),
    },
    Pack {
        id: "tinyasr-en-es-it-pt",
        languages: &["es", "it", "pt"],
        file: PackFile::new(
            "en-es-it-pt.tzf.gz",
            "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
            32_201_841,
        ),
    },
    Pack {
        id: "tinyasr-ar",
        languages: &["ar"],
        file: PackFile::new(
            "ar.tzf.gz",
            "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3",
            31_288_180,
        ),
    },
    Pack {
        id: "tinyasr-zh",
        languages: &["zh"],
        file: PackFile::new(
            "zh.tzf.gz",
            "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
            37_248_428,
        ),
    },
    Pack {
        id: "tinyasr-ja",
        languages: &["ja"],
        file: PackFile::new(
            "ja.tzf.gz",
            "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
            38_764_152,
        ),
    },
];

/// What [`engine_tinyasr`](super::engine_tinyasr) needs of a pack.
pub struct PackFiles {
    pub pack: PathBuf,
    pub vad: PathBuf,
}

fn dir() -> PathBuf {
    let dir = fleetify_core::fleetify_home()
        .join("models")
        .join("tinyasr");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn by_id(id: &str) -> Option<&'static Pack> {
    PACKS.iter().find(|pack| pack.id == id)
}

/// Whether `id` is one of TinyASR's packs.
pub fn is_pack(id: &str) -> bool {
    by_id(id).is_some()
}

/// The pack on this computer that writes down `language`. Hashes its files the
/// first time they're asked for in this process, so call it off the async
/// runtime.
pub fn find(language: &str) -> Option<PackFiles> {
    let knows = |pack: &&Pack| pack.languages.contains(&language);
    let pack = PACKS.iter().find(knows)?;
    let is_here = pack.file.is_here() && VAD.is_here();
    is_here.then(|| PackFiles {
        pack: pack.file.path(),
        vad: VAD.path(),
    })
}

/// The packs as [`models::list`](super::models::list) gives Whisper's, each
/// with its languages.
pub fn list() -> Vec<Value> {
    let packs = PACKS.iter().map(|pack| {
        json!({
            "id": pack.id,
            "name": NAME,
            "size_mb": pack.size_mb(),
            "languages": pack.languages,
            "downloaded": pack.file.is_here() && VAD.is_here(),
        })
    });
    packs.collect()
}

/// Downloads the pack `id`, and what tells speech from silence unless that is
/// here. Its progress counts both.
pub async fn download(events: &dyn EventSink, id: &str, cancel: Arc<AtomicBool>) -> Value {
    /// Two packs can be on their way at once, and both want that file.
    static VAD_COMES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let say = |said: Value| events.emit("voice-model-progress", said);

    let Some(pack) = by_id(id) else {
        return json!({ "ok": false, "code": "BAD_MODEL", "error": "unknown model" });
    };
    let total = VAD.pin.size + pack.file.pin.size;
    let mut before = 0;
    for file in [&VAD, &pack.file] {
        let progress = |received: u64, _| {
            say(json!({ "id": id, "received": before + received, "total": total }));
        };
        let alone = match file.name == VAD.name {
            true => Some(VAD_COMES.lock().await),
            false => None,
        };
        let reply = download_to(&file.url(), &file.path(), file.pin, &cancel, progress).await;
        drop(alone);
        if reply["ok"] != true {
            if reply["code"] == "CANCELLED" {
                say(json!({ "id": id, "cancelled": true }));
            }
            return reply;
        }
        before += file.pin.size;
    }
    say(json!({ "id": id, "received": total, "total": total, "done": true }));
    json!({ "ok": true, "received": total, "total": total, "done": true })
}
