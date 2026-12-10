//! A provider's own SQLite database, read the one way the adapters may
//! ([`read`]): read-only, never created, with no journal or `-wal` made or
//! taken away beside it, and only for as long as a listing reads it. The
//! `-shm` of one in WAL mode is the exception, below.
//!
//! A read-only connection isn't enough for that. SQLite reads a database in
//! WAL mode with its `-wal` and `-shm` beside it, and makes them when they
//! aren't there, as they aren't once every connection of the provider's has
//! closed; a connection that only reads can't take them away again. And it
//! deletes a `-wal` it finds beside an empty database. So every connection
//! here goes through a VFS of its own ([`VFS`]), which opens the database,
//! its journals and its `-wal` read-only, never makes them, and deletes
//! nothing: SQLite reads the database as it is, or fails.
//!
//! The `-shm` is the exception. SQLite opens it itself, read-write, through
//! the database file's own methods, which this VFS doesn't see. A reader
//! shares it the way every reader of a WAL database does: it may write its
//! read mark there, and when no other connection has it open, rebuild the
//! index it holds from the `-wal`. That index is all the `-shm` holds, and
//! the provider rebuilds it the same way. A database whose `-wal` is there
//! is read only when its `-shm` is too ([`layout`]), so none is made; only
//! if the provider's last connection closes between that look and the open
//! can SQLite make a `-shm` that stays behind until the provider's next.
//!
//! Two databases are read another way, or not at all ([`Layout`]). One in
//! WAL mode without its `-wal`, as the provider leaves it when it has
//! closed it, has every write in its main file: it is read as a file that
//! doesn't change (`immutable`), which reads nothing beside it, and the
//! read counts only if no `-wal` appeared and the file didn't change while
//! it ran. One whose `-wal` is there without its `-shm` isn't read: SQLite
//! would make the `-shm`, which is the provider's to do.

use std::ffi::{c_char, c_int, CStr};
use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use libsqlite3_sys as ffi;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection};

use super::{files, off_runtime};

/// How long a read waits for the provider's own write to finish.
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);

/// The VFS every connection here goes through ([`register`]).
const VFS: &CStr = c"fleetify-provider-read";

/// How a SQLite database's header starts.
const MAGIC: &[u8] = b"SQLite format 3\0";

/// How long a SQLite database's header is.
const HEADER_BYTES: u64 = 100;

/// What `query` gives, run on a read-only connection to the provider's
/// database at `db`. `None` when there is no such file. An error when it is
/// there and can't be opened, isn't a SQLite database, can't be read
/// without making a file beside it, changed while it was read as one that
/// doesn't change, or `query` fails.
///
/// The connection is closed before this returns, once SQLite has finished
/// what it was doing: nothing here gives up on a step SQLite has started,
/// which would go on running all the same, unseen. The listing that reads
/// has a deadline of its own, and stops waiting for this then (`bounded`).
pub(super) async fn read<T>(
    db: &Path,
    query: impl AsyncFnOnce(&mut SqliteConnection) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let path = db.to_path_buf();
    let Some(layout) = off_runtime(move || layout(&path)).await?? else {
        return Ok(None);
    };
    register()?;
    let mut conn = SqliteConnectOptions::new()
        .filename(db)
        .read_only(true)
        .create_if_missing(false)
        .immutable(matches!(layout, Layout::Settled(_)))
        .vfs(VFS.to_string_lossy())
        .busy_timeout(BUSY_TIMEOUT)
        .connect()
        .await
        .map_err(|e| format!("could not open the database: {e}"))?;
    let read = query(&mut conn).await;
    // This waits for SQLite to finish its step, and to close.
    let _ = conn.close().await;
    if let Layout::Settled(before) = layout {
        let path = db.to_path_buf();
        if off_runtime(move || settled(&path)).await?? != Some(before) {
            return Err("the database changed while it was read".to_string());
        }
    }
    read.map(Some)
}

/// How SQLite reads a database without making a file beside it.
enum Layout {
    /// As it is, through [`VFS`]: one in rollback-journal mode, or in WAL
    /// mode with its `-wal` and `-shm` beside it.
    Live,
    /// As a file that doesn't change: one in WAL mode without a `-wal`,
    /// whose every write is in the main file. What the file was before the
    /// read, which it has to be after it too ([`settled`]).
    Settled(Stamp),
}

/// What tells a file that changed from one that didn't: its size, when it
/// was last written, and when it was made, where the system says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl Stamp {
    /// The stamp of the file `meta` describes. An error when the system
    /// doesn't say when it was last written.
    fn of(meta: &Metadata) -> Result<Self, String> {
        let modified = meta
            .modified()
            .map_err(|e| format!("could not tell when the database was last written: {e}"))?;
        Ok(Self {
            len: meta.len(),
            modified,
            created: meta.created().ok(),
        })
    }
}

/// How the database at `db` is read ([`Layout`]). `None` when there is no
/// such file. An error when it isn't a regular file holding a SQLite
/// database, or its `-wal` is there without its `-shm`, or what is beside
/// it can't be told.
///
/// This reads the disk: call it from a blocking task.
fn layout(db: &Path) -> Result<Option<Layout>, String> {
    let Some((header, meta)) =
        files::head(db, HEADER_BYTES).map_err(|e| format!("could not read the database: {e}"))?
    else {
        return Ok(None);
    };
    if u64::try_from(header.len()).unwrap_or(0) < HEADER_BYTES || !header.starts_with(MAGIC) {
        return Err("it isn't a SQLite database".to_string());
    }
    if is_there(&beside(db, "-wal"))? {
        if !is_there(&beside(db, "-shm"))? {
            return Err(
                "its write-ahead log is there without its index, which reading it would make"
                    .to_string(),
            );
        }
        return Ok(Some(Layout::Live));
    }
    // The versions a database is written and read with (bytes 18 and 19)
    // are 2 in WAL mode.
    if header[18] == 2 || header[19] == 2 {
        return Ok(Some(Layout::Settled(Stamp::of(&meta)?)));
    }
    Ok(Some(Layout::Live))
}

/// What the WAL database at `db` is now, as long as it has no `-wal`.
/// `None` once it has one. An error when that can't be told.
///
/// This reads the disk: call it from a blocking task.
fn settled(db: &Path) -> Result<Option<Stamp>, String> {
    if is_there(&beside(db, "-wal"))? {
        return Ok(None);
    }
    let meta =
        std::fs::metadata(db).map_err(|e| format!("could not look at the database again: {e}"))?;
    Stamp::of(&meta).map(Some)
}

/// Whether anything is at `path`, a link included. An error when that
/// can't be told.
fn is_there(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("could not look beside the database: {e}")),
    }
}

/// The file SQLite keeps beside the database at `db`: its name, and then
/// `suffix`.
fn beside(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// SQLite's default VFS, which [`VFS`] hands its work to ([`register`]).
static BASE: AtomicPtr<ffi::sqlite3_vfs> = AtomicPtr::new(ptr::null_mut());

/// Register [`VFS`] with SQLite, once for the process: SQLite's default
/// VFS, the same methods with the same data, but for [`open`] and
/// [`delete`]. It isn't made the default: only a connection that names it
/// goes through it. An error when SQLite has no default VFS, or turns this
/// one down.
fn register() -> Result<(), String> {
    static REGISTERED: OnceLock<c_int> = OnceLock::new();
    let code = *REGISTERED.get_or_init(|| {
        // SAFETY: a null name asks for the default VFS, which SQLite keeps
        // for as long as the process runs, or null when it has none.
        let base = unsafe { ffi::sqlite3_vfs_find(ptr::null()) };
        if base.is_null() {
            return ffi::SQLITE_ERROR;
        }
        BASE.store(base, Ordering::Release);
        // SAFETY: `base` is a VFS SQLite registered, valid for as long as
        // the process runs. This copies it.
        let mut vfs = unsafe { *base };
        vfs.pNext = ptr::null_mut();
        vfs.zName = VFS.as_ptr();
        vfs.xOpen = Some(open);
        vfs.xDelete = Some(delete);
        // SAFETY: the VFS is leaked, so it outlives every connection; its
        // name is a static C string; each of its methods is the default
        // VFS's, which reads the same data it does there, or one of this
        // module's, which hand the work to the default VFS's.
        unsafe { ffi::sqlite3_vfs_register(Box::leak(Box::new(vfs)), 0) }
    });
    if code == ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(format!(
            "SQLite turned down the VFS a provider's database is read through ({code})"
        ))
    }
}

/// What SQLite keeps beside a database, as it opens it: the database
/// itself, its rollback journal, its write-ahead log, a super-journal. Not
/// a temporary file, which goes elsewhere and is deleted as it closes.
const BESIDE: c_int = ffi::SQLITE_OPEN_MAIN_DB
    | ffi::SQLITE_OPEN_MAIN_JOURNAL
    | ffi::SQLITE_OPEN_WAL
    | ffi::SQLITE_OPEN_SUPER_JOURNAL;

/// [`VFS`]'s `xOpen`, which SQLite calls with the arguments that takes: the
/// default VFS's, with the database, its journals and its `-wal` opened
/// read-only, and never made (the `-shm` doesn't come through here: see the
/// module's notes). A `-wal` opened so is never written: SQLite doesn't
/// checkpoint a read-only log.
unsafe extern "C" fn open(
    _vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    let flags = if flags & BESIDE == 0 {
        flags
    } else {
        let writing =
            ffi::SQLITE_OPEN_CREATE | ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_EXCLUSIVE;
        (flags & !writing) | ffi::SQLITE_OPEN_READONLY
    };
    let base = BASE.load(Ordering::Acquire);
    if base.is_null() {
        return ffi::SQLITE_CANTOPEN;
    }
    // SAFETY: SQLite calls this only through the VFS `register` made after
    // it set `base`, SQLite's default VFS, which lives as long as the
    // process.
    let Some(base_open) = (unsafe { (*base).xOpen }) else {
        return ffi::SQLITE_CANTOPEN;
    };
    // SAFETY: the default VFS's own xOpen, given itself and SQLite's
    // arguments as they came, but for flags that ask for less.
    unsafe { base_open(base, name, file, flags, out_flags) }
}

/// [`VFS`]'s `xDelete`: nothing is deleted. A connection that only reads
/// asks for it when it finds a write-ahead log beside an empty database.
extern "C" fn delete(_vfs: *mut ffi::sqlite3_vfs, _name: *const c_char, _sync_dir: c_int) -> c_int {
    ffi::SQLITE_IOERR_DELETE
}
