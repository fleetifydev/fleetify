//! The Kimi Code adapter: which Kimi Code sessions are open.
//!
//! A process that opens a Kimi Code session writes a presence marker into
//! the session's folder,
//! `~/.kimi-code/sessions/<project>/<session>/presence/<pid>-<uuid>.json`
//! (`$KIMI_CODE_HOME` stands for `~/.kimi-code` where it is set), and
//! deletes it when it lets the session go or exits (kimi-code 2.9.1's
//! `sessionPresenceService.ts`). A marker names its process and when that
//! started. One that crashed leaves its marker behind, so a marker counts
//! only while its process runs and started no later than that
//! ([`process::started_by`]). kimi writes a marker in one step (a rename)
//! and never rewrites it: `kimi` is never run here, its files are only
//! read.
//!
//! Every process that opens a session writes one: the terminal UI, a
//! print-mode run (`kimi -p`), `kimi acp` for an editor, `kimi web` and the
//! desktop app, the VS Code extension. The marker doesn't say which, so each
//! counts as a terminal. A marker another machine wrote (a home shared over
//! the network) can't be checked here: kimi counts it as open, and so does
//! this, held by no process it can name.
//!
//! What a session is doing comes from its lock, `locks/sessions/<session>.lock`
//! in the home folder (`sessionLockService.ts`), which kimi holds from the
//! start of a turn until a few seconds after the session stops being busy.
//! A held lock is at work. kimi writes down nothing that tells a turn that
//! waits on the user from one at work, so that one counts as working too.
//! A session without a held lock is idle.
//!
//! A session's folder and title come from its `state.json`. A title kimi
//! took from the first prompt (`replaceable`) is left out: only one it
//! generated or the user set is used. Nothing of a conversation is read,
//! nor the prompt `state.json` keeps.
//!
//! Fleetify's own runs (`kimi acp`) are left out by their process, which
//! Fleetify registers while it runs ([`spawned`]), or by the process it
//! started that one from (npm's `.cmd` launcher on Windows), and by the id
//! their row keeps.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::Value;
use sqlx::SqlitePool;

use super::{
    bounded, files, off_runtime, own, process, spawned, AccountListing, ExternalState,
    ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "kimi-code";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Kimi Code";

/// The presence marker and the lock this version of kimi writes.
const FILE_VERSION: u64 = 1;

/// How many generations up from a marker's process a run of Fleetify's is
/// looked for (`own::leave_out_lineage`): on Windows, Fleetify starts npm's
/// `.cmd` launcher, which starts kimi as its child, and a native build
/// relaunches itself once to apply an update it has staged.
const OWN_GENERATIONS: usize = 1;

/// What is open under the System account, the one listing: a `kimi` the
/// user runs keeps its sessions in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let home = kimi_home();
    let listed = bounded(TOOL, async move {
        off_runtime(move || open_sessions(&home)).await?
    })
    .await;
    let sessions = match listed {
        Ok(sessions) => own::leave_out_lineage(pool, sessions, since, OWN_GENERATIONS).await,
        Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Kimi Code's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where kimi keeps its state: `$KIMI_CODE_HOME` when it is set, else
/// `~/.kimi-code`, on every system.
fn kimi_home() -> PathBuf {
    std::env::var_os("KIMI_CODE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| fleetify_core::user_home().join(".kimi-code"))
}

/// The sessions open under kimi's `home`: those with a marker whose process
/// holds them. Nothing when kimi has no sessions folder there. An error when
/// a folder that may hold a marker can't be read, or a marker this version
/// doesn't read stands for a process that runs: what is open is unknown
/// then.
fn open_sessions(home: &Path) -> Result<Vec<LiveSession>, String> {
    let unreadable = |e: std::io::Error| format!("could not read Kimi Code's sessions folder: {e}");
    let projects = match std::fs::read_dir(home.join("sessions")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let host = this_host();
    let mut open = Vec::new();
    // `sessions/<project>/<session>/`. kimi's own files beside the projects
    // (`.index-cache`, `.index-dirty`) start with a dot.
    for project in projects {
        let project = project.map_err(unreadable)?;
        if project.file_name().to_string_lossy().starts_with('.')
            || !project.file_type().map_err(unreadable)?.is_dir()
        {
            continue;
        }
        let sessions = match std::fs::read_dir(project.path()) {
            Ok(entries) => entries,
            // Gone since the folder was read.
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(unreadable(e)),
        };
        for session in sessions {
            let session = session.map_err(unreadable)?;
            let name = session.file_name();
            let Some(id) = name.to_str().filter(|id| is_session_id(id)) else {
                continue;
            };
            let id = id.to_string();
            if !session.file_type().map_err(unreadable)?.is_dir() {
                continue;
            }
            let dir = session.path();
            if let Some(holder) = holder(&dir.join("presence"), host.as_deref())? {
                open.push(live_session(home, &dir, id, holder, host.as_deref()));
            }
        }
    }
    Ok(open)
}

/// Whether `id` can be the id kimi gives a session (`session_<uuid>`), and
/// so one folder's name.
fn is_session_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// What holds a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    /// A process on this machine, which runs.
    Here(i64),
    /// A process another machine names, which can't be checked here.
    Elsewhere,
}

/// A presence marker, as far as this reads it.
#[derive(Deserialize)]
struct Marker {
    version: u64,
    pid: i64,
    #[serde(rename = "startedAt")]
    started_at: f64,
    #[serde(default)]
    hostname: Option<String>,
}

/// What holds the session whose markers are in `presence`, going by the
/// first marker that counts. `None` when none does, or the session has no
/// presence folder. `host` is this machine's name, where it can be read.
///
/// - A marker whose process runs and started no later than it says counts.
/// - So does one another machine wrote, as kimi counts it.
/// - One that can't be read for good, or that this version doesn't read,
///   leaves what is open unknown, unless the process its name gives doesn't
///   run at all: then whatever it says, it holds nothing.
fn holder(presence: &Path, host: Option<&str>) -> Result<Option<Holder>, String> {
    let unreadable =
        |e: std::io::Error| format!("could not read a Kimi Code session's presence folder: {e}");
    let entries = match std::fs::read_dir(presence) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(e)),
    };
    let mut elsewhere = false;
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name();
        // `<pid>-<uuid>.json`. The `.json.tmp` kimi stages a marker in first
        // isn't one, as kimi's own reader has it.
        let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
            continue;
        };
        let named_pid = stem
            .split('-')
            .next()
            .and_then(|pid| pid.parse::<i64>().ok());
        let bytes = match files::read(&entry.path(), files::MAX_BYTES) {
            Ok(Some((bytes, _))) => bytes,
            // Let go since the folder was read.
            Ok(None) => continue,
            Err(e) => return Err(format!("could not read a Kimi Code presence marker: {e}")),
        };
        let marker = serde_json::from_slice::<Marker>(&bytes)
            .ok()
            .filter(|marker| marker.version == FILE_VERSION && marker.pid > 0)
            .and_then(|marker| Some((moment(marker.started_at)?, marker)));
        let Some((started_at, marker)) = marker else {
            if named_pid.is_some_and(process::runs) {
                return Err("a Kimi Code presence marker isn't one this version reads".to_string());
            }
            continue;
        };
        if is_other_host(marker.hostname.as_deref(), host) {
            elsewhere = true;
            continue;
        }
        if process::started_by(marker.pid, started_at) {
            return Ok(Some(Holder::Here(marker.pid)));
        }
    }
    Ok(elsewhere.then_some(Holder::Elsewhere))
}

/// Whether `named`, the machine a marker or a lock names, is another one
/// than `host`, this one. Not when either is unknown: kimi leaves the name
/// empty where it has none.
fn is_other_host(named: Option<&str>, host: Option<&str>) -> bool {
    match (named.filter(|named| !named.is_empty()), host) {
        (Some(named), Some(host)) => named != host,
        _ => false,
    }
}

/// A moment as kimi writes it: milliseconds from the Unix epoch. `None` for
/// a number that is negative, not finite, or past what the system holds as
/// a moment (`as` saturates, and the sum is checked).
fn moment(millis: f64) -> Option<SystemTime> {
    if !millis.is_finite() || millis < 0.0 {
        return None;
    }
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(millis as u64))
}

/// This machine's name, as kimi writes it into a marker (`os.hostname()`).
/// `None` where it can't be read.
#[cfg(unix)]
fn this_host() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: `name` has room for `name.len()` bytes, all `gethostname`
    // writes.
    let done = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) };
    if done != 0 {
        return None;
    }
    // A name cut short has no NUL: it can't be compared.
    let end = name.iter().position(|&byte| byte == 0)?;
    String::from_utf8(name[..end].to_vec()).ok()
}

/// On Windows, as Node reads it there (libuv's `uv_os_gethostname`):
/// Winsock's `GetHostNameW`. Winsock is started for it once, and never
/// stopped.
#[cfg(windows)]
fn this_host() -> Option<String> {
    use std::sync::OnceLock;

    use windows_sys::Win32::Networking::WinSock::{GetHostNameW, WSAStartup, WSADATA};

    static STARTED: OnceLock<bool> = OnceLock::new();
    let started = *STARTED.get_or_init(|| {
        let mut data = std::mem::MaybeUninit::<WSADATA>::zeroed();
        // SAFETY: `data` has room for the WSADATA the call fills in.
        unsafe { WSAStartup(0x0202, data.as_mut_ptr()) == 0 }
    });
    if !started {
        return None;
    }
    // libuv's buffer: room for any host name, and its NUL.
    let mut name = [0u16; 256];
    let room = i32::try_from(name.len()).unwrap_or(i32::MAX);
    // SAFETY: `name` has room for `room` UTF-16 units, all the call writes.
    if unsafe { GetHostNameW(name.as_mut_ptr(), room) } != 0 {
        return None;
    }
    let end = name.iter().position(|&unit| unit == 0)?;
    String::from_utf16(&name[..end]).ok()
}

/// Elsewhere the name isn't read, so every marker counts as this machine's.
#[cfg(not(any(unix, windows)))]
fn this_host() -> Option<String> {
    None
}

/// Session `id` in `dir`, held by `holder`, as the listing has it.
///
/// A row may be made of it once its `state.json` gives a folder, a process
/// on this machine holds it, and it is no session another one spawned.
/// Without that it is open all the same: a row it has already stays open.
fn live_session(
    home: &Path,
    dir: &Path,
    id: String,
    holder: Holder,
    host: Option<&str>,
) -> LiveSession {
    let state = read_state(dir, &id);
    let cwd = state
        .as_ref()
        .and_then(|state| state.cwd.clone())
        .unwrap_or_default();
    let pid = match holder {
        Holder::Here(pid) => Some(pid),
        Holder::Elsewhere => None,
    };
    let here = pid.is_some();
    let surfaceable = here && !cwd.is_empty() && state.as_ref().is_some_and(|state| !state.child);
    let working = lock_held(home, &id, host);
    LiveSession {
        tool: TOOL,
        cwd,
        where_: ExternalWhere::Terminal,
        state: if working {
            ExternalState::Working
        } else {
            ExternalState::Idle
        },
        pid,
        short_id: None,
        name: state.and_then(|state| state.title),
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: here,
        surfaceable,
        upstream_id: id,
    }
}

/// What a session's `state.json` says of it, as far as this reads it.
struct State {
    /// The folder it works in.
    cwd: Option<String>,
    /// The title kimi generated or the user set.
    title: Option<String>,
    /// Whether another session spawned it.
    child: bool,
}

/// The fields of `state.json` this reads, each on its own: one of another
/// type costs that field alone. The prompt it keeps is never read into it.
#[derive(Deserialize)]
struct StateFile {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    title: Value,
    #[serde(default, rename = "titleKind")]
    title_kind: Value,
    #[serde(default, rename = "isCustomTitle")]
    is_custom_title: Value,
    #[serde(default, rename = "customTitle")]
    custom_title: Value,
    #[serde(default)]
    cwd: Value,
    #[serde(default, rename = "workDir")]
    work_dir: Value,
    #[serde(default)]
    custom: Option<CustomFields>,
}

/// The fields of `state.json`'s `custom` this reads.
#[derive(Deserialize)]
struct CustomFields {
    #[serde(default)]
    cwd: Value,
    #[serde(default)]
    child_session_kind: Value,
    #[serde(default)]
    parent_session_id: Value,
}

/// The `state.json` of session `id` in `dir`, or in its older place,
/// `session-meta/`. `None` when neither can be read, or it is another
/// session's: a new session has its marker before its first `state.json`.
fn read_state(dir: &Path, id: &str) -> Option<State> {
    let read = |path: PathBuf| {
        let (bytes, _) = files::read(&path, files::MAX_BYTES).ok().flatten()?;
        Some(bytes)
    };
    let bytes = read(dir.join("state.json"))
        .or_else(|| read(dir.join("session-meta").join("state.json")))?;
    let file: StateFile = serde_json::from_slice(&bytes).ok()?;
    if file.id.as_str().is_some_and(|named| named != id) {
        return None;
    }
    let text = |value: &Value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let custom = file.custom.as_ref();
    // The folder as kimi's own index reads it (`recoverCwd`).
    let cwd = text(&file.cwd)
        .or_else(|| text(&file.work_dir))
        .or_else(|| custom.and_then(|custom| text(&custom.cwd)));
    let child = custom.is_some_and(|custom| {
        custom.child_session_kind.as_str() == Some("child")
            || text(&custom.parent_session_id).is_some()
    });
    Some(State {
        cwd,
        title: title_of(&file),
        child,
    })
}

/// The title of a session's `state.json` when kimi generated it or the user
/// set it, read as kimi reads it (`normalizeSessionTitle`). A title kimi
/// took from the first prompt (`replaceable`), and one that says neither,
/// is the prompt's own text, and is left out.
fn title_of(file: &StateFile) -> Option<String> {
    let kind = match file.title_kind.as_str() {
        Some(kind @ ("replaceable" | "generated" | "custom")) => Some(kind),
        _ => None,
    };
    let (title, kind) = match file.title.as_str() {
        Some(title) if file.is_custom_title.as_bool() == Some(true) => (title, "custom"),
        Some(title) => (title, kind.unwrap_or("replaceable")),
        None => (file.custom_title.as_str()?, "custom"),
    };
    let title = title.trim();
    (matches!(kind, "generated" | "custom") && !title.is_empty()).then(|| title.to_string())
}

/// A session lock, as far as this reads it.
#[derive(Deserialize)]
struct Lock {
    version: u64,
    pid: i64,
    #[serde(rename = "startedAt")]
    started_at: f64,
    #[serde(default)]
    hostname: Option<String>,
}

/// Whether kimi holds session `id`'s lock, which it does while the session
/// is busy: its process runs on this machine and started no later than it
/// took the lock. A lock that can't be read, that another machine took or
/// that a process left behind is free, as kimi reads it. The lock's token
/// is never read into it.
fn lock_held(home: &Path, id: &str, host: Option<&str>) -> bool {
    let path = home
        .join("locks")
        .join("sessions")
        .join(format!("{id}.lock"));
    let Some(lock) = files::read(&path, files::MAX_BYTES)
        .ok()
        .flatten()
        .and_then(|(bytes, _)| serde_json::from_slice::<Lock>(&bytes).ok())
        .filter(|lock| lock.version == FILE_VERSION && lock.pid > 0)
    else {
        return false;
    };
    !is_other_host(lock.hostname.as_deref(), host)
        && moment(lock.started_at).is_some_and(|at| process::started_by(lock.pid, at))
}
