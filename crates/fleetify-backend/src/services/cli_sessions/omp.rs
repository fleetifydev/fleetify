//! The oh-my-pi adapter: which `omp` sessions are open.
//!
//! The first `omp` that writes a session holds a lease on it, a lock of the
//! system's, until it exits, closes the session or switches to another
//! (oh-my-pi 19.4.9's `session-storage.ts` and `file-lock.ts`). The system
//! lets the lease go with its process, so one that crashed leaves nothing
//! behind. `omp` tells an open session by it, with a check that never takes
//! the lease, and so does this ([`leases`]): taken even for an instant, a
//! lease would turn a session away from its own file. `omp` is never run
//! here.
//!
//! - On Linux and macOS, the lease is a lock on an empty file of the
//!   session's, `~/.omp/run/session-owners/<session>.lock`, which stays
//!   when the lease goes. The file is opened read-only and the system asked
//!   whether a lock is on it.
//! - On Windows, it is a mutex whose name is a hash of the path that file
//!   would have. The system's list of names is read, and the mutex never
//!   opened. The sessions come from the files `omp` keeps them in.
//!
//! The lease says nothing of who holds it (the terminal UI, a run in print
//! mode, an editor over ACP), so each counts as a terminal. `omp` tells what
//! a session is doing to its terminal alone, so every one is idle here.
//! `omp gc` takes leases for a moment too, and a session it looks at then
//! counts as open for a pass.
//!
//! A session's folder and title come from the first two lines of its file,
//! `~/.omp/agent/sessions/<folder>/<time>_<session>.jsonl`; the conversation
//! that follows them isn't read. A title is one `omp` generated or the user
//! set. A session without a file yet (its first turn hasn't started), and
//! a subagent's, which `omp` keeps elsewhere, are open all the same, and
//! get no row.
//!
//! Fleetify's own runs (`omp acp`) are left out by the session they have
//! open, which Fleetify registers while they run ([`spawned`]), since the
//! lease names no process, and by the id their row keeps.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use sqlx::SqlitePool;

use super::{
    files, off_runtime, own, spawned, AccountListing, ExternalState, ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "oh-my-pi";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "oh-my-pi";

/// The most of a session's file that is read for its first two lines. `omp`
/// keeps the first to 256 bytes, and the second to a few hundred.
const HEAD_BYTES: u64 = 64 * 1024;

/// How much of a session's file is read at a time: little, so that hardly
/// anything past its first two lines is.
const READ_BYTES: usize = 512;

/// What is open under the System account, the one listing: an `omp` the
/// user runs keeps its leases in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let places = places();
    let listing = async move {
        let sessions = off_runtime(move || open_sessions(&places)).await??;
        // omp lets one process at a time hold a session.
        Ok(own::leave_out_resumed(sessions, since))
    };
    let sessions = own::list_others(TOOL, pool, since, 0, listing).await;
    if let Err(why) = &sessions {
        tracing::debug!("a listing of oh-my-pi's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where omp keeps what this reads.
struct Places {
    /// Its folder in the home folder, `~/.omp`.
    root: PathBuf,
    /// The folder it keeps its data in, sessions included, once the user
    /// has moved that there (`omp config migrate`).
    data: Option<PathBuf>,
    /// The folder it keeps its state in, leases included, likewise.
    state: Option<PathBuf>,
    /// The folder the user keeps an agent in.
    agent: Option<PathBuf>,
}

/// Where omp keeps its leases and sessions, as it resolves them: in
/// `~/.omp` (`$PI_CONFIG_DIR` gives that another name), and on Linux and
/// macOS in `omp` under `$XDG_STATE_HOME` and `$XDG_DATA_HOME` once those
/// folders exist. `$PI_CODING_AGENT_DIR` stands for `~/.omp/agent`.
fn places() -> Places {
    let env = |key: &str| std::env::var_os(key).filter(|value| !value.is_empty());
    let xdg = |key: &str| {
        env(key)
            .filter(|_| cfg!(unix))
            .map(|dir| Path::new(&dir).join("omp"))
    };
    let name = std::env::var("PI_CONFIG_DIR")
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| ".omp".to_string());
    // Under the home folder, whatever it starts with.
    let name = name.trim_start_matches(std::path::is_separator);
    Places {
        root: fleetify_core::user_home().join(name),
        data: xdg("XDG_DATA_HOME"),
        state: xdg("XDG_STATE_HOME"),
        agent: env("PI_CODING_AGENT_DIR").map(PathBuf::from),
    }
}

impl Places {
    /// The folders that name the leases. `omp` uses the second once it
    /// exists; one that started before that still goes by the first.
    fn owners(&self) -> Vec<PathBuf> {
        [Some(&self.root), self.state.as_ref()]
            .into_iter()
            .flatten()
            .map(|dir| dir.join("run").join("session-owners"))
            .collect()
    }
}

/// The sessions open per omp's leases. Nothing when there is none. An
/// error when that can't be told: what is open is unknown then.
fn open_sessions(places: &Places) -> Result<Vec<LiveSession>, String> {
    Ok(held_sessions(places)?
        .into_iter()
        .map(|(id, files)| {
            let header = files.iter().find_map(|file| read_header(file, &id));
            live_session(id, header)
        })
        .collect())
}

/// The sessions whose lease a process holds, each with what may be the file
/// omp keeps it in. An error when a folder that names the leases can't be
/// read, or a lease can't be told held or free.
#[cfg(unix)]
fn held_sessions(places: &Places) -> Result<Vec<(String, Vec<PathBuf>)>, String> {
    let mut held = std::collections::BTreeSet::new();
    for owners in places.owners() {
        held.extend(leases::held_in(&owners)?);
    }
    if held.is_empty() {
        return Ok(Vec::new());
    }
    let (mut files, unread) = session_files(places, |id| held.contains(id));
    if let Some(e) = unread {
        tracing::debug!(
            "could not read all of oh-my-pi's sessions, \
             so a row may not be made for what is open: {e}"
        );
    }
    Ok(held
        .into_iter()
        .map(|id| {
            let files = files.remove(&id).unwrap_or_default();
            (id, files)
        })
        .collect())
}

/// On Windows, where the leases leave no files, the sessions are those omp
/// keeps files for, so an error when those can't all be read too. One
/// without a file isn't found: it would get no row.
#[cfg(windows)]
fn held_sessions(places: &Places) -> Result<Vec<(String, Vec<PathBuf>)>, String> {
    let locks = leases::held()
        .map_err(|e| format!("could not read the system's list of oh-my-pi's leases: {e}"))?;
    if locks.is_empty() {
        return Ok(Vec::new());
    }
    let mut owners = Vec::new();
    for dir in places.owners() {
        owners.push(leases::as_node_spells(&dir).ok_or_else(|| {
            "the home folder isn't one oh-my-pi's leases can be told by".to_string()
        })?);
    }
    let (files, unread) = session_files(places, |id| {
        owners
            .iter()
            .any(|owners| locks.contains(&leases::lock_name(owners, id)))
    });
    if let Some(e) = unread {
        return Err(format!("could not read oh-my-pi's sessions: {e}"));
    }
    Ok(files.into_iter().collect())
}

/// Whether `id` can be a session's, as omp names a lease after it: one it
/// doesn't take as it is, it names by a hash of it.
fn is_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// omp's leases on Linux and macOS, as `unix.rs` in omp's `file_lock` asks
/// the system about them.
#[cfg(unix)]
mod leases {
    use std::io::{self, ErrorKind};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use super::{files, is_session_id};

    /// What asks the system for a lock that stands in another's way. On
    /// Linux, one that goes with an open file, as omp's do.
    #[cfg(target_os = "linux")]
    const ASK: libc::c_int = libc::F_OFD_GETLK;

    /// On macOS, any at all: its answer takes in those of `flock`, which
    /// omp's are.
    #[cfg(not(target_os = "linux"))]
    const ASK: libc::c_int = libc::F_GETLK;

    /// The sessions whose lease, named in `owners`, a process holds. None
    /// when there is no such folder. An error when it can't be read, or a
    /// lease in it can't be told held or free.
    ///
    /// An error too when the folder isn't one that this user owns and no
    /// one else may enter. omp takes no lease in such a folder, and goes
    /// on without: that none is held says nothing then.
    pub(super) fn held_in(owners: &Path) -> Result<Vec<String>, String> {
        let unreadable = |e: io::Error| format!("could not read oh-my-pi's leases: {e}");
        let meta = match std::fs::symlink_metadata(owners) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(unreadable(e)),
        };
        // SAFETY: `getuid` takes nothing and can't fail.
        let user = unsafe { libc::getuid() };
        if !meta.is_dir() || meta.uid() != user || meta.mode() & 0o077 != 0 {
            return Err("oh-my-pi's leases aren't in a folder that is this user's alone".into());
        }
        let mut held = Vec::new();
        for entry in std::fs::read_dir(owners).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            let name = entry.file_name();
            let id = name.to_str().and_then(|name| name.strip_suffix(".lock"));
            let Some(id) = id.filter(|id| is_session_id(id)) else {
                continue;
            };
            let is_held = is_held(&entry.path())
                .map_err(|e| format!("could not tell whether an oh-my-pi lease is held: {e}"))?;
            if is_held {
                held.push(id.to_string());
            }
        }
        Ok(held)
    }

    /// Whether a process holds the lease whose file is at `path`: the system
    /// names a lock that would keep this from reading all of it. Nothing is
    /// locked to ask. Not when there is no such file.
    fn is_held(path: &Path) -> io::Result<bool> {
        let Some((file, _)) = files::open(path)? else {
            return Ok(false);
        };
        // SAFETY: plain integers, for which zero is valid. Zero is also the
        // whole file (`SEEK_SET`, from its start, to its end), and the
        // process that `F_OFD_GETLK` wants named: none.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_RDLCK as libc::c_short;
        // SAFETY: `file` is open, and `lock` is a `flock` the call reads and
        // writes.
        if unsafe { libc::fcntl(file.as_raw_fd(), ASK, &mut lock) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(lock.l_type != libc::F_UNLCK as libc::c_short)
    }
}

/// omp's leases on Windows, as `mod.rs` and `windows.rs` in omp's
/// `file_lock` name them and list them.
#[cfg(windows)]
mod leases {
    use std::collections::HashSet;
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr;

    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{NtOpenDirectoryObject, NtQueryDirectoryObject};
    use windows_sys::Win32::Foundation::{
        RtlNtStatusToDosError, NTSTATUS, OBJ_CASE_INSENSITIVE, STATUS_MORE_ENTRIES,
        STATUS_NO_MORE_ENTRIES, UNICODE_STRING,
    };
    use xxhash_rust::xxh64::xxh64;

    /// What the name of each of omp's locks starts with.
    const PREFIX: &str = "omp-file-lock-";

    /// The seeds of the two hashes in a lock's name.
    const HIGH_SEED: u64 = 0x4f4d_502d_4c4f_434b;
    const LOW_SEED: u64 = 0x5049_2d46_494c_454c;

    /// Where the system keeps the names that are global, as omp's are.
    const DIRECTORY: &str = r"\BaseNamedObjects";

    /// The right to list a directory of names (`DIRECTORY_QUERY`).
    const DIRECTORY_QUERY: u32 = 1;

    /// How much room the list of names is first given, and the most: room
    /// for tens of thousands.
    const FIRST_ROOM: usize = 64 * 1024;
    const MOST_ROOM: usize = 4 * 1024 * 1024;

    /// One name in the list (`OBJECT_DIRECTORY_INFORMATION`).
    #[repr(C)]
    struct Entry {
        name: UNICODE_STRING,
        kind: UNICODE_STRING,
    }

    /// The name of the lock that stands for the lease on session `id`, when
    /// the leases are named in `owners` ([`as_node_spells`]).
    pub(super) fn lock_name(owners: &str, id: &str) -> String {
        let path = format!(r"{owners}\{id}.lock");
        let high = xxh64(path.as_bytes(), HIGH_SEED);
        let low = xxh64(path.as_bytes(), LOW_SEED);
        format!("{PREFIX}{high:016x}{low:016x}")
    }

    /// `path` as node's `path.resolve` spells it, which is how omp hashes
    /// it: with `\` between its parts, and none that is empty, `.` or `..`.
    /// The case stays as it is. `None` for a path that isn't a whole one,
    /// or isn't Unicode.
    pub(super) fn as_node_spells(path: &Path) -> Option<String> {
        let path = path.to_str()?.replace('/', r"\");
        let drive = path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && path.get(1..3) == Some(r":\");
        let root = if drive {
            3
        } else if path.starts_with(r"\\") {
            2
        } else {
            return None;
        };
        let (root, rest) = path.split_at(root);
        let mut parts = Vec::new();
        for part in rest.split('\\') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        Some(format!("{root}{}", parts.join(r"\")))
    }

    /// The names of omp's locks that are held now, whatever each is on:
    /// those in the system's list of global names, which says only that a
    /// name is in use. A mutex isn't opened to ask: an open one is one omp
    /// couldn't take.
    ///
    /// The list is read in one go, which is what makes it true of one
    /// moment. An error when it has more names than there is room for.
    pub(super) fn held() -> io::Result<HashSet<String>> {
        let directory = open_directory()?;
        let mut room = FIRST_ROOM;
        loop {
            // Numbers of 8 bytes: the entries hold pointers.
            let mut buffer = vec![0u64; room / size_of::<u64>()];
            let bytes = u32::try_from(room).unwrap_or(u32::MAX);
            let (mut context, mut written) = (0u32, 0u32);
            // SAFETY: `directory` is open, `buffer` has room for `bytes`
            // bytes, and the other two pointers are to locals the call
            // writes.
            let status = unsafe {
                NtQueryDirectoryObject(
                    directory.as_raw_handle(),
                    buffer.as_mut_ptr().cast(),
                    bytes,
                    false,
                    true,
                    &mut context,
                    &mut written,
                )
            };
            match status {
                STATUS_NO_MORE_ENTRIES => return Ok(HashSet::new()),
                STATUS_MORE_ENTRIES if room < MOST_ROOM => {
                    room = room.saturating_mul(2);
                    continue;
                }
                STATUS_MORE_ENTRIES => {
                    return Err(io::Error::other("it is longer than this reads"));
                }
                status => succeeded(status)?,
            }
            let written = usize::try_from(written).unwrap_or(usize::MAX).min(room);
            let entries = buffer.as_ptr().cast::<Entry>();
            let mut names = HashSet::new();
            for nth in 0..written / size_of::<Entry>() {
                // SAFETY: the entry is whole within the bytes the call
                // wrote to `buffer`, which is aligned for it, and any bytes
                // make a valid one.
                let entry = unsafe { entries.add(nth).read() };
                // An empty one ends the list.
                if entry.name.Buffer.is_null() {
                    break;
                }
                // SAFETY: the call points a name into `buffer`, which is
                // still there, at as many bytes of UTF-16 as it says.
                let name = unsafe {
                    std::slice::from_raw_parts(
                        entry.name.Buffer.cast_const(),
                        usize::from(entry.name.Length / 2),
                    )
                };
                names.extend(
                    String::from_utf16(name)
                        .ok()
                        .filter(|name| name.starts_with(PREFIX)),
                );
            }
            return Ok(names);
        }
    }

    /// [`DIRECTORY`], open to list its names.
    fn open_directory() -> io::Result<OwnedHandle> {
        let path: Vec<u16> = DIRECTORY.encode_utf16().collect();
        let length = u16::try_from(size_of_val(path.as_slice())).unwrap_or(u16::MAX);
        let name = UNICODE_STRING {
            Length: length,
            MaximumLength: length,
            Buffer: path.as_ptr().cast_mut(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: u32::try_from(size_of::<OBJECT_ATTRIBUTES>()).unwrap_or(u32::MAX),
            RootDirectory: ptr::null_mut(),
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: ptr::null(),
            SecurityQualityOfService: ptr::null(),
        };
        let mut directory = ptr::null_mut();
        // SAFETY: `attributes`, the name in it and that name's text outlive
        // the call, which only reads them, and `directory` takes the handle.
        succeeded(unsafe { NtOpenDirectoryObject(&mut directory, DIRECTORY_QUERY, &attributes) })?;
        // SAFETY: the call succeeded, so this is an open handle, and nothing
        // else owns it.
        Ok(unsafe { OwnedHandle::from_raw_handle(directory) })
    }

    /// `status`, as an error when it is one.
    fn succeeded(status: NTSTATUS) -> io::Result<()> {
        if status >= 0 {
            return Ok(());
        }
        // SAFETY: a plain value in, and one out.
        let code = unsafe { RtlNtStatusToDosError(status) };
        Err(io::Error::from_raw_os_error(code.cast_signed()))
    }
}

/// What may be the files omp keeps the sessions in that `wanted` says yes
/// to, by session: every `<time>_<session>.jsonl` in a folder of the `sessions` of the
/// default agent, the one the user keeps elsewhere, and each profile's
/// (`profiles/<name>/agent`, or `profiles/<name>` in the data folder). With
/// the last error, when a folder could not be read.
fn session_files(
    places: &Places,
    wanted: impl Fn(&str) -> bool,
) -> (HashMap<String, Vec<PathBuf>>, Option<io::Error>) {
    let mut unread = None;
    let mut agents = vec![places.root.join("agent")];
    agents.extend(places.agent.clone());
    for profile in paths_in(&places.root.join("profiles"), &mut unread) {
        agents.push(profile.join("agent"));
    }
    if let Some(data) = &places.data {
        agents.push(data.clone());
        agents.extend(paths_in(&data.join("profiles"), &mut unread));
    }
    let mut files: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for agent in agents {
        for folder in paths_in(&agent.join("sessions"), &mut unread) {
            for file in paths_in(&folder, &mut unread) {
                let name = file.file_name().and_then(|name| name.to_str());
                if let Some(id) = name.and_then(session_of).filter(|id| wanted(id)) {
                    files.entry(id.to_string()).or_default().push(file);
                }
            }
        }
    }
    (files, unread)
}

/// What is in the folder `dir`. Nothing when there is no such folder, or it
/// is a file. Why it can't be read goes into `unread`.
fn paths_in(dir: &Path, unread: &mut Option<io::Error>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) => paths.push(entry.path()),
                    Err(e) => *unread = Some(e),
                }
            }
        }
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
        Err(e) => *unread = Some(e),
    }
    paths
}

/// The session a file's name gives, `<time>_<session>.jsonl`. `None` for
/// any other name.
fn session_of(name: &str) -> Option<&str> {
    let (_, id) = name.strip_suffix(".jsonl")?.split_once('_')?;
    is_session_id(id).then_some(id)
}

/// What the first lines of a session's file say of it.
struct Header {
    /// The folder it works in.
    cwd: Option<String>,
    /// The title omp generated or the user set.
    title: Option<String>,
    /// Whether it is a terminal's, and not the browser extension's.
    terminal: bool,
}

/// One of the first two lines of a session's file, as far as this reads it.
/// Each field is read on its own: one of another type costs that field
/// alone.
#[derive(Deserialize)]
struct Line {
    #[serde(default, rename = "type")]
    kind: Value,
    #[serde(default)]
    title: Value,
    #[serde(default)]
    source: Value,
    #[serde(default)]
    id: Value,
    #[serde(default)]
    cwd: Value,
    #[serde(default)]
    origin: Value,
}

/// What the file at `path`, of session `id`, says of it in its first two
/// lines: the title, which a file of an older omp doesn't start with, and
/// the header. `None` when they can't be read, or are another session's.
fn read_header(path: &Path, id: &str) -> Option<Header> {
    let (file, _) = files::open(path).ok().flatten()?;
    let mut file = BufReader::with_capacity(READ_BYTES, file.take(HEAD_BYTES));
    let mut line = || {
        let mut bytes = Vec::new();
        file.read_until(b'\n', &mut bytes).ok()?;
        serde_json::from_slice::<Line>(&bytes).ok()
    };
    let mut header = line()?;
    let mut title = None;
    if header.kind.as_str() == Some("title") {
        title = matches!(header.source.as_str(), Some("auto" | "user"))
            .then(|| text(&header.title))
            .flatten();
        header = line()?;
    }
    if header.kind.as_str() != Some("session") || header.id.as_str() != Some(id) {
        return None;
    }
    Some(Header {
        // As it stands: a folder's name may start or end in a space.
        cwd: header
            .cwd
            .as_str()
            .filter(|cwd| !cwd.is_empty())
            .map(str::to_string),
        title,
        terminal: header.origin.as_str() != Some("chrome"),
    })
}

/// The text `value` is, unless it is blank.
fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// Session `id` as the listing has it, with what its file says of it.
///
/// A row may be made of it when it is a terminal's, and its file gives a
/// folder. Without that it is open all the same: a row it has already stays
/// open.
fn live_session(id: String, header: Option<Header>) -> LiveSession {
    let terminal = header.as_ref().is_none_or(|header| header.terminal);
    let (cwd, name) = header.map_or((None, None), |header| (header.cwd, header.title));
    let cwd = cwd.unwrap_or_default();
    LiveSession {
        tool: TOOL,
        upstream_id: id,
        surfaceable: terminal && !cwd.is_empty(),
        cwd,
        where_: ExternalWhere::Terminal,
        state: ExternalState::Idle,
        pid: None,
        short_id: None,
        name,
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: terminal,
    }
}
