//! What Fleetify 0.4.0 kept in the storage of its web view: the last version
//! whose window was a web page. Each system's engine has a format of its own.
//!
//! - WebKit, on Linux and macOS, has an SQLite file for each origin.
//! - Chromium, on Windows, has one database for all of them: a LevelDB, or an
//!   SQLite file where a newer WebView2 made or moved it.
//!
//! Its files stay as they are. A copy is read, in a folder that only the user
//! may open and that is removed again. Whatever goes wrong is logged and no
//! more than that, with nothing of what the files say.

use std::collections::BTreeMap;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use fleetify_core::private_fs::{self, Links};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions as _, Connection as _, SqliteConnection};

use super::{level_db, LONGEST, NAMES};
use crate::paths::IDENTIFIER;

/// How long the app's start waits for the values.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// How large the files may be together, in bytes. Chromium's have what the
/// sites keep that were open in the browser too.
const MOST: u64 = 128 * 1024 * 1024;

/// Why a storage wasn't read, without a path or a value.
#[derive(Debug, thiserror::Error)]
pub(super) enum Unread {
    #[error("{0}")]
    File(io::ErrorKind),
    #[error("SQLite's error {0}")]
    Sqlite(String),
    #[error("it is too large")]
    TooLarge,
    #[error("it keeps changing")]
    Changing,
    #[error("its format isn't known")]
    Unknown,
}

impl From<io::Error> for Unread {
    fn from(error: io::Error) -> Self {
        Self::File(error.kind())
    }
}

impl From<sqlx::Error> for Unread {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::Io(error) => error.into(),
            sqlx::Error::Database(error) => error
                .code()
                .map_or(Self::Unknown, |code| Self::Sqlite(code.into())),
            _ => Self::Unknown,
        }
    }
}

/// What the page that the backend served on `port` kept under [`NAMES`]. Empty
/// if that is nothing, or can't be read.
pub(super) fn values(port: u16) -> BTreeMap<String, String> {
    let (tell, told) = mpsc::channel();
    // Neither a slow disk nor a panic in there keeps the app from starting.
    let reader = std::thread::Builder::new().name("old-settings".to_owned());
    let started = reader.spawn(move || {
        let _ = tell.send(first(&stores(port), port));
    });
    if let Err(error) = started {
        tracing::warn!(kind = %error.kind(), "couldn't look for the settings of Fleetify 0.4.0");
        return BTreeMap::new();
    }
    told.recv_timeout(LONGEST_WAIT).unwrap_or_else(|error| {
        tracing::warn!(%error, "gave up on the settings of Fleetify 0.4.0");
        BTreeMap::new()
    })
}

/// Where a page's storage may be.
#[derive(Debug)]
enum Store {
    /// The SQLite file of one origin.
    WebKit(PathBuf),
    /// The SQLite file of all origins.
    Chromium(PathBuf),
    /// The folder of a LevelDB, which has all origins too.
    LevelDb(PathBuf),
}

/// The storages there are, the one to ask first at the front. The Tauri app left
/// the web view's folder to Tauri, which has it in the app's own data on Linux
/// and Windows. On macOS WebKit itself names it after the app.
fn stores(port: u16) -> Vec<Store> {
    if cfg!(target_os = "macos") {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        let data = home.join("Library/WebKit").join(IDENTIFIER);
        let data = data.join("WebsiteData");
        return webkit(&data.join("Default"), &data.join("LocalStorage"), port);
    }
    let Some(data) = dirs::data_local_dir() else {
        return Vec::new();
    };
    let data = data.join(IDENTIFIER);
    if cfg!(windows) {
        chromium(&data.join("EBWebView").join("Default"))
    } else {
        webkit(&data.join("storage"), &data.join("localstorage"), port)
    }
}

/// WebKit's: in a folder for each origin under `by_origin`, or a file for each in
/// `flat`, as on Linux and on older Macs. A WebKit that uses folders moves the
/// file into one.
fn webkit(by_origin: &Path, flat: &Path, port: u16) -> Vec<Store> {
    let inside = |folder: &Path| {
        let inside = std::fs::read_dir(folder).into_iter().flatten();
        inside.flatten().map(|entry| entry.path())
    };
    // The folders are named after hashes with a salt: of the page's origin, and
    // in there of the origin that a frame in the page has. A file says which.
    let origin = webkit_origin(port);
    let own = inside(by_origin)
        .flat_map(|page| inside(&page))
        .filter(|folder| {
            std::fs::read(folder.join("origin")).is_ok_and(|says| says.starts_with(&origin))
        })
        .map(|folder| folder.join("LocalStorage").join("localstorage.sqlite3"));
    own.chain([flat.join(format!("http_127.0.0.1_{port}.localstorage"))])
        .filter(|file| file.is_file())
        .map(Store::WebKit)
        .collect()
}

/// The origin of the page, in itself, as WebKit writes it down: how long each
/// text is, that it has a byte for each letter, the text, and that there is a port.
fn webkit_origin(port: u16) -> Vec<u8> {
    let port = port.to_le_bytes();
    let origin = [&b"\x04\0\0\0\x01http\x09\0\0\0\x01127.0.0.1\x01"[..], &port].concat();
    origin.repeat(2)
}

/// Chromium's, in the folder of a profile. It removes the LevelDB once all of that
/// is in the SQLite file.
fn chromium(profile: &Path) -> Vec<Store> {
    let file = profile.join("LocalStorage");
    let folder = profile.join("Local Storage").join("leveldb");
    let file = file.is_file().then_some(Store::Chromium(file));
    let folder = folder.is_dir().then_some(Store::LevelDb(folder));
    file.into_iter().chain(folder).collect()
}

/// The values of the first of `stores` that has any.
fn first(stores: &[Store], port: u16) -> BTreeMap<String, String> {
    for store in stores {
        match read(store, port) {
            Ok(values) if values.is_empty() => {}
            Ok(values) => return values,
            Err(why) => tracing::warn!(%why, "couldn't read the settings of Fleetify 0.4.0"),
        }
    }
    BTreeMap::new()
}

fn read(store: &Store, port: u16) -> Result<BTreeMap<String, String>, Unread> {
    let folder = tempfile::tempdir()?;
    let to = folder.path();
    private_fs::restrict_dir(to, Links::Skip)?;
    let values = match store {
        Store::WebKit(file) => copy_sqlite(file, to).and_then(|file| read_webkit(&file)),
        Store::Chromium(file) => copy_sqlite(file, to).and_then(|file| read_chromium(&file, port)),
        Store::LevelDb(from) => {
            copy(|| level_db_files(from), to).and_then(|dir| read_level_db(&dir, port))
        }
    };
    if let Err(error) = folder.close() {
        let kind = error.kind();
        tracing::warn!(%kind, "couldn't remove the copy of the settings of Fleetify 0.4.0");
    }
    values
}

fn read_webkit(file: &Path) -> Result<BTreeMap<String, String>, Unread> {
    let rows = ask(file, async |db| {
        let rows = sqlx::query_as("SELECT key, value FROM ItemTable");
        rows.fetch_all(db).await
    })?;
    let rows: Vec<(String, Vec<u8>)> = rows;
    Ok(named(rows, |value| utf16(&value)))
}

fn read_chromium(file: &Path, port: u16) -> Result<BTreeMap<String, String>, Unread> {
    const ROWS: &str = "SELECT key, value, value_compression_type FROM map_entries \
                        JOIN maps ON maps.row_id = map_entries.map_id WHERE storage_key = ?";
    let origin = format!("http://127.0.0.1:{port}/").into_bytes();
    let rows = ask(file, async |db| {
        sqlx::query_as(ROWS).bind(origin).fetch_all(db).await
    })?;
    let rows: Vec<(Vec<u8>, Vec<u8>, i64)> = rows;
    let rows = rows
        .into_iter()
        .filter_map(|(key, value, packed)| Some((chromium_text(&key)?, (value, packed))));
    Ok(named(rows, |(value, packed)| match packed {
        0 => chromium_text(&value),
        1 => chromium_text(&unpack(&value)?),
        _ => None,
    }))
}

fn read_level_db(dir: &Path, port: u16) -> Result<BTreeMap<String, String>, Unread> {
    let origin = format!("_http://127.0.0.1:{port}\0");
    let found = level_db::values(dir, origin.as_bytes())?.into_iter();
    let found = found.filter_map(|(key, value)| Some((chromium_text(&key)?, value)));
    Ok(named(found, |value| chromium_text(&value)))
}

/// Those of [`NAMES`], as `text` reads them.
fn named<T>(
    rows: impl IntoIterator<Item = (String, T)>,
    text: impl Fn(T) -> Option<String>,
) -> BTreeMap<String, String> {
    let own = rows
        .into_iter()
        .filter(|(name, _)| NAMES.contains(&name.as_str()));
    own.filter_map(|(name, value)| {
        let value = text(value);
        if value.is_none() {
            tracing::warn!(name, "couldn't read a setting of Fleetify 0.4.0");
        }
        Some((name, value?))
    })
    .collect()
}

/// A text of Chromium's. Its first byte says how the rest is written.
fn chromium_text(bytes: &[u8]) -> Option<String> {
    match bytes.split_first()? {
        (0, text) => utf16(text),
        // Latin-1, whose letters have the numbers that Unicode gives them.
        (1, text) => Some(text.iter().copied().map(char::from).collect()),
        _ => None,
    }
}

fn utf16(bytes: &[u8]) -> Option<String> {
    let (units, rest) = bytes.as_chunks();
    let units: Vec<u16> = units.iter().copied().map(u16::from_le_bytes).collect();
    // JavaScript's texts may have half a letter.
    rest.is_empty().then(|| String::from_utf16_lossy(&units))
}

/// A value that Chromium packed with zstd.
fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    // Two bytes for a letter at most. What is longer is too long to take over.
    const MOST: usize = 2 * LONGEST + 1;
    let mut value = Vec::new();
    let unpacking = ruzstd::decoding::StreamingDecoder::new(packed).ok()?;
    let mut unpacking = unpacking.take(u64::try_from(MOST).ok()? + 1);
    unpacking.read_to_end(&mut value).ok()?;
    (value.len() <= MOST).then_some(value)
}

/// Asks the SQLite database in `file`, a copy, which SQLite may bring up to date.
fn ask<T>(
    file: &Path,
    question: impl AsyncFnOnce(&mut SqliteConnection) -> sqlx::Result<T>,
) -> Result<T, Unread> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut db = SqliteConnectOptions::new().filename(file).connect().await?;
        let answer = question(&mut db).await;
        // Before its folder goes: Windows removes no file that is open.
        db.close().await?;
        Ok(answer?)
    })
}

/// Copies an SQLite database into `to`, with what wasn't moved into it yet.
fn copy_sqlite(file: &Path, to: &Path) -> Result<PathBuf, Unread> {
    let name = file.file_name().ok_or(Unread::Unknown)?;
    let files = || {
        let all = ["", "-wal", "-journal"].map(|end| {
            let mut name = name.to_owned();
            name.push(end);
            file.with_file_name(name)
        });
        Ok(all.into_iter().filter(|file| file.exists()).collect())
    };
    Ok(copy(files, to)?.join(name))
}

/// The files of a LevelDB that say what is in it.
fn level_db_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let files = std::fs::read_dir(dir)?.map(|entry| Ok(entry?.path()));
    let mut files = files.collect::<io::Result<Vec<_>>>()?;
    files.retain(|file| {
        let is = |end: &str| file.extension().is_some_and(|own| own == end);
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let counts = name == "CURRENT" || name.starts_with("MANIFEST-");
        counts || ["ldb", "sst", "log"].into_iter().any(is)
    });
    files.sort();
    Ok(files)
}

/// Copies the files that `find` names into a folder in `to`, as they all were at
/// one moment. After an update the old app's web view may still be ending: it
/// writes them, moves them, and on Windows may have one to itself. So whatever
/// goes wrong with a file is tried again for a while, as there is no second start
/// that looks for them.
fn copy(find: impl Fn() -> io::Result<Vec<PathBuf>>, to: &Path) -> Result<PathBuf, Unread> {
    const TRIES: usize = 15;
    const PAUSE: Duration = Duration::from_millis(200);
    let look = || -> io::Result<Vec<(PathBuf, u64, SystemTime)>> {
        let files = find()?.into_iter().map(|file| {
            let now = std::fs::metadata(&file)?;
            Ok((file, now.len(), now.modified()?))
        });
        files.collect()
    };
    let try_it = |to: &Path| {
        let before = look()?;
        if before.iter().map(|(_, size, _)| size).sum::<u64>() > MOST {
            return Err(Unread::TooLarge);
        }
        std::fs::create_dir(to)?;
        for (file, ..) in &before {
            std::fs::copy(file, to.join(file.file_name().unwrap_or_default()))?;
        }
        Ok(look()? == before)
    };
    let mut last = Unread::Changing;
    for number in 0..TRIES {
        let to = to.join(number.to_string());
        match try_it(&to) {
            Ok(true) => return Ok(to),
            Ok(false) => last = Unread::Changing,
            Err(why @ Unread::File(_)) => last = why,
            Err(why) => return Err(why),
        }
        std::thread::sleep(PAUSE);
    }
    Err(last)
}
