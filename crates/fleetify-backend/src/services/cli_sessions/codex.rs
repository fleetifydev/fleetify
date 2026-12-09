//! The Codex CLI adapter: which threads the shared Codex daemon has loaded
//! for a terminal's `codex`.
//!
//! Codex's terminal UI runs its threads in a daemon that every `codex` of
//! one Codex home shares (checked against codex 0.174.0). The daemon's
//! control socket is `<home>/app-server-control/app-server-control.sock`:
//! a Unix-domain socket, on Windows too, that speaks the app-server's
//! JSON-RPC over a WebSocket. The adapter connects, introduces itself
//! (`initialize`), and asks two things of it, both read-only:
//!
//! - `thread/loaded/list`: the threads loaded now.
//! - `thread/read` of each, without its turns: its folder, its name, how it
//!   runs (`status`), where it came from (`source`, `originator`), and
//!   whether another thread spawned it.
//!
//! Nothing of a thread's conversation is asked for. The protocol is marked
//! experimental, so every field is read on its own: a thread whose answer
//! this can't read is open all the same, and no row is made of it.
//!
//! A thread stays loaded a little after the `codex` that had it closes
//! (`thread_unload_delay_secs`), so its row closes a pass or two late. A
//! run without the daemon (`--no-daemon`, `codex exec`) isn't loaded there,
//! and isn't listed.
//!
//! Fleetify's own threads run in an app-server of their own, which the
//! daemon doesn't see. One that a terminal resumed is left out by the name
//! Fleetify introduced itself with ([`FLEETIFY_ORIGINATOR`]) and by the id
//! its row keeps.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, HandshakeError, Message, WebSocket};

use super::{off_runtime, own, spawned, AccountListing, ExternalState, ExternalWhere, LiveSession};
use crate::models::account::SYSTEM_ACCOUNT_ID;
use crate::services::accounts;

/// The provider, as in `sessions.tool`. The accounts know Codex by it too
/// ([`accounts::config_dir_spec`]).
pub(super) const TOOL: &str = "codex-cli";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Codex CLI";

/// What Codex records as the originator of a thread that Fleetify's own
/// Codex runs started: the name they introduce themselves by
/// (`initialize` in `fleetify_agents::codex::protocol::open_thread`).
const FLEETIFY_ORIGINATOR: &str = "fleet";

/// The name this adapter introduces itself by. It starts no thread, so no
/// thread is ever recorded under it.
const CLIENT_NAME: &str = "fleetify_sessions";

/// How long one read or write on the socket may take.
const IO_TIMEOUT: Duration = Duration::from_millis(1500);

/// How long a whole listing of one Codex home may take, its talk with the
/// daemon to the end of its close included ([`Bounded`]).
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// The most pages of loaded threads asked for. The daemon gives them all on
/// one unless it is asked for less, so a listing that would need more is
/// unknown.
const MAX_PAGES: usize = 8;

/// The most threads read (`thread/read`). Those listed past it are open all
/// the same, and go without what that would say of them.
const MAX_THREADS: usize = 64;

/// The most messages that may come before the answer to a request: the
/// daemon's notifications, which this doesn't ask for and skips.
const MAX_SKIPPED: usize = 256;

/// The largest message read from the daemon.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;

/// What is open in the daemon of every Codex home, one listing per home
/// ([`codex_homes`]), in its order. A listing that fails says why, at
/// debug level: the poller says it louder when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let homes = off_runtime(codex_homes).await.unwrap_or_else(|why| {
        tracing::debug!("could not look for the Codex homes: {why}");
        vec![(
            SYSTEM_ACCOUNT_ID.to_string(),
            accounts::codex_system_config_dir(),
        )]
    });
    futures_util::future::join_all(
        homes
            .into_iter()
            .map(|(account_id, home)| list_home(pool, account_id, home)),
    )
    .await
}

/// Every Codex home a terminal's `codex` may run in, with the account it
/// is: System's (where `CODEX_HOME` points in Fleetify's environment, else
/// `~/.codex`), and the `~/.codex-<name>` homes the user made. When
/// `CODEX_HOME` points at one of those, the two are one home, listed once,
/// under the folder's id, as Claude Code's are (`claude::claude_accounts`).
/// An account added in Fleetify is a home of Fleetify's own, which its
/// runs use without the daemon.
fn codex_homes() -> Vec<(String, PathBuf)> {
    let system = accounts::codex_system_config_dir();
    let discovered = accounts::discovered_config_dirs(TOOL);
    let system_resolved = fleetify_core::canonicalize_or_keep(&system);
    let mut homes = Vec::new();
    if !discovered
        .iter()
        .any(|(_, dir)| fleetify_core::canonicalize_or_keep(dir) == system_resolved)
    {
        homes.push((SYSTEM_ACCOUNT_ID.to_string(), system));
    }
    homes.extend(
        discovered
            .into_iter()
            .map(|(name, dir)| (format!("{}{name}", accounts::DISCOVERED_PREFIX), dir)),
    );
    homes
}

/// One home's listing: the threads its daemon has loaded, without the runs
/// of Fleetify's own.
async fn list_home(pool: &SqlitePool, account_id: String, home: PathBuf) -> AccountListing {
    let since = spawned::since_now();
    let socket = home
        .join("app-server-control")
        .join("app-server-control.sock");
    let listing = async {
        let sessions = loaded(socket, account_id.clone()).await?;
        own::leave_out(pool, sessions, since).await
    };
    let sessions = tokio::time::timeout(LIST_TIMEOUT, listing)
        .await
        .unwrap_or_else(|_| Err(too_long()));
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Codex CLI's threads failed: {why}");
    }
    AccountListing {
        account_id: Some(account_id),
        sessions,
    }
}

/// [`loaded_threads`] of the daemon at `socket`, on the blocking pool,
/// within [`LIST_TIMEOUT`].
///
/// Work on the blocking pool can't be stopped from here. So the talk holds
/// itself to the deadline ([`Bounded`]), and lets go of the socket by then.
/// The wait for it gives up at that moment all the same, for a step no
/// deadline reaches: a connect the system holds up while the daemon accepts
/// none, say. And no listing talks to a daemon that another listing's talk
/// is still with ([`Talking`]): it is unknown instead.
async fn loaded(socket: PathBuf, account_id: String) -> Result<Vec<LiveSession>, String> {
    let Some(talking) = Talking::start(&socket) else {
        return Err("the last listing of this Codex home hasn't ended yet".to_string());
    };
    let deadline = Instant::now() + LIST_TIMEOUT;
    let work = off_runtime(move || {
        let _talking = talking;
        loaded_threads(&socket, &account_id, deadline)
    });
    match tokio::time::timeout(LIST_TIMEOUT, work).await {
        Ok(Ok(loaded)) => loaded,
        Ok(Err(why)) => Err(why),
        Err(_) => Err(too_long()),
    }
}

/// Why a listing that ran out of time ([`LIST_TIMEOUT`]) has nothing.
fn too_long() -> String {
    format!(
        "listing the Codex daemon's threads took longer than {} s",
        LIST_TIMEOUT.as_secs()
    )
}

/// The sockets of the Codex homes whose daemon a listing talks to now
/// ([`Talking`]).
static TALKING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// A listing's talk with the daemon at a socket, from before it starts on
/// the blocking pool to its end there, a panic included: while it lasts,
/// no other listing starts one with that daemon.
struct Talking(PathBuf);

impl Talking {
    /// The talk with the daemon at `socket`. `None` while another goes on.
    fn start(socket: &Path) -> Option<Self> {
        let mut talking = TALKING.lock().unwrap_or_else(PoisonError::into_inner);
        talking
            .insert(socket.to_path_buf())
            .then(|| Self(socket.to_path_buf()))
    }
}

impl Drop for Talking {
    fn drop(&mut self) {
        TALKING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// Why a talk with the daemon ended early.
enum Fault {
    /// No daemon answers there, or what answers doesn't take the WebSocket
    /// this talks on: nothing is open in it, as far as this can know.
    NotThere(String),
    /// The daemon is there, and the talk with it broke off, or it didn't
    /// say which threads it has loaded: what is open is unknown.
    Broken(String),
}

/// The threads the daemon at `socket` has loaded, as `account_id`'s, in a
/// talk that ends by `deadline`. Empty when no daemon runs there, or what
/// runs there doesn't take a WebSocket. An error when the socket can't be
/// connected to for another reason, or the talk with it broke off, ran out
/// of time, or didn't come to which threads are loaded.
fn loaded_threads(
    socket: &Path,
    account_id: &str,
    deadline: Instant,
) -> Result<Vec<LiveSession>, String> {
    match std::fs::symlink_metadata(socket) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("could not look for the Codex daemon's socket: {e}")),
    }
    // The blocking pool may have started this late.
    if Instant::now() >= deadline {
        return Err(too_long());
    }
    let talked = match uds::connect(socket, IO_TIMEOUT) {
        Ok(stream) => talk(Bounded { stream, deadline }),
        Err(e) if no_listener(&e) => Err(Fault::NotThere(format!(
            "no Codex daemon answers on its socket: {e}"
        ))),
        Err(e) => Err(Fault::Broken(format!(
            "could not connect to the Codex daemon's socket: {e}"
        ))),
    };
    let threads = match talked {
        Ok(threads) => threads,
        Err(Fault::NotThere(why)) => {
            tracing::debug!("{why}");
            return Ok(Vec::new());
        }
        Err(Fault::Broken(why)) => return Err(why),
    };
    Ok(threads
        .iter()
        .filter_map(|(id, thread)| live_thread(id, thread.as_ref(), account_id))
        .collect())
}

/// Whether a connect that failed with `e` says no daemon listens on the
/// socket: the file went away, or nothing listens on it (a daemon that
/// ended leaves it behind). Where no socket can be connected to at all
/// (`uds`), no daemon ever does. Any other failure, a socket this may not
/// connect to say, leaves a daemon that may be there and hold threads.
fn no_listener(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::NotFound | ErrorKind::ConnectionRefused | ErrorKind::Unsupported
    )
}

/// The talk with the daemon on `stream`: the threads it has loaded, each
/// with what `thread/read` answered for it (`None` when it answered with
/// an error, or with nothing this reads, and for a thread past
/// [`MAX_THREADS`], which isn't asked about).
fn talk<S: Read + Write>(stream: S) -> Result<Vec<(String, Option<Value>)>, Fault> {
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE));
    let (mut ws, _) =
        tungstenite::client::client_with_config("ws://localhost/", stream, Some(config)).map_err(
            |e| match e {
                // The socket timed out or failed (a read that times out
                // stops the handshake midway): a daemon may be there.
                HandshakeError::Interrupted(_) => {
                    Fault::Broken("the Codex daemon didn't answer in time".to_string())
                }
                HandshakeError::Failure(tungstenite::Error::Io(e)) => {
                    Fault::Broken(format!("the Codex daemon's socket failed: {e}"))
                }
                HandshakeError::Failure(e) => {
                    Fault::NotThere(format!("the Codex daemon refused a WebSocket: {e}"))
                }
            },
        )?;
    // A daemon took the WebSocket. One that won't say which threads it has
    // loaded may hold any: what is open is unknown then.
    let mut rpc = Rpc {
        ws: &mut ws,
        next: 0,
    };
    let hello = rpc.call(
        "initialize",
        json!({"clientInfo": {"name": CLIENT_NAME, "title": "Fleetify", "version": env!("CARGO_PKG_VERSION")}}),
    )?;
    if hello.is_err() {
        return Err(Fault::Broken(
            "the Codex daemon refused to be introduced".to_string(),
        ));
    }
    rpc.notify("initialized", json!({}))?;

    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let params = match &cursor {
            Some(cursor) => json!({"cursor": cursor}),
            None => json!({}),
        };
        let page = rpc.call("thread/loaded/list", params)?.map_err(|_| {
            Fault::Broken("the Codex daemon refused to list its loaded threads".to_string())
        })?;
        let Some(data) = page.get("data").and_then(Value::as_array) else {
            return Err(Fault::Broken(
                "the Codex daemon's loaded threads aren't a list this reads".to_string(),
            ));
        };
        // A thread of unknown identity is loaded all the same: skipping it
        // would close its row, so a page that names one any other way, or a
        // cursor that is neither text nor null, makes the listing unknown.
        for entry in data {
            let Some(id) = entry.as_str() else {
                return Err(Fault::Broken(
                    "the Codex daemon named a loaded thread in a way this doesn't read".to_string(),
                ));
            };
            ids.push(id.to_string());
        }
        cursor = match page.get("nextCursor") {
            None | Some(Value::Null) => None,
            Some(Value::String(next)) => Some(next.clone()),
            Some(_) => {
                return Err(Fault::Broken(
                    "the Codex daemon's next page of loaded threads isn't one this reads"
                        .to_string(),
                ));
            }
        };
        if cursor.is_none() {
            break;
        }
    }
    // The threads on the pages left are loaded too, and which they are is
    // unknown: a row of one would be closed.
    if cursor.is_some() {
        return Err(Fault::Broken(format!(
            "the Codex daemon lists its loaded threads on more than {MAX_PAGES} pages"
        )));
    }

    let mut threads = Vec::with_capacity(ids.len());
    for (read_so_far, id) in ids.into_iter().enumerate() {
        // A thread past the most read is kept without what `thread/read`
        // would say: it is open, its row stays open, and none is made of it.
        let thread = if read_so_far < MAX_THREADS {
            let read = rpc.call(
                "thread/read",
                json!({"threadId": id, "includeTurns": false}),
            )?;
            read.ok().and_then(|answer| answer.get("thread").cloned())
        } else {
            None
        };
        threads.push((id, thread));
    }
    // Wait for the daemon to answer the close, so that it sees the talk
    // end rather than break off, until the listing's time is up. What it
    // sends meanwhile is dropped.
    if ws.close(None).is_ok() {
        for _ in 0..MAX_SKIPPED {
            match ws.read() {
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => {}
            }
        }
    }
    Ok(threads)
}

/// JSON-RPC requests on the daemon's WebSocket, one at a time.
struct Rpc<'a, S: Read + Write> {
    ws: &'a mut WebSocket<S>,
    next: u64,
}

impl<S: Read + Write> Rpc<'_, S> {
    /// Ask `method` with `params`, and wait for its answer: the result, or
    /// the error the daemon answered with. A fault when the socket fails
    /// or closes first, or too much else comes first.
    fn call(&mut self, method: &str, params: Value) -> Result<Result<Value, Value>, Fault> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        for _ in 0..MAX_SKIPPED {
            let message = self
                .ws
                .read()
                .map_err(|e| Fault::Broken(format!("the Codex daemon's socket failed: {e}")))?;
            let text = match message {
                Message::Text(text) => text,
                Message::Close(_) => {
                    return Err(Fault::Broken("the Codex daemon hung up".to_string()))
                }
                _ => continue,
            };
            let Ok(answer) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            // A notification, or a request of the daemon's own: not ours.
            if answer.get("method").is_some()
                || answer.get("id").and_then(Value::as_u64) != Some(id)
            {
                continue;
            }
            return Ok(match answer.get("error") {
                Some(error) => Err(error.clone()),
                None => Ok(answer.get("result").cloned().unwrap_or(Value::Null)),
            });
        }
        Err(Fault::Broken(format!(
            "the Codex daemon sent too much before answering {method}"
        )))
    }

    /// Tell the daemon `method`, with `params`, and wait for nothing.
    fn notify(&mut self, method: &str, params: Value) -> Result<(), Fault> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn send(&mut self, message: Value) -> Result<(), Fault> {
        self.ws
            .send(Message::text(message.to_string()))
            .map_err(|e| Fault::Broken(format!("the Codex daemon's socket failed: {e}")))
    }
}

/// Thread `id` as the listing has it, from what `thread/read` answered
/// (`None` when it gave nothing this reads, or wasn't asked). `None` for a
/// thread that isn't one someone has open: a thread another one spawned,
/// one that keeps nothing on disk, one Fleetify's own runs started, and one
/// that was let go since it was listed.
fn live_thread(id: &str, thread: Option<&Value>, account_id: &str) -> Option<LiveSession> {
    let text = |key: &str| {
        thread
            .and_then(|thread| thread.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let spawned_by_another = text("parentThreadId").is_some()
        || thread
            .and_then(|thread| thread.get("source"))
            .is_some_and(|source| source.get("subAgent").is_some());
    let ephemeral = thread
        .and_then(|thread| thread.get("ephemeral"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if spawned_by_another || ephemeral || text("originator") == Some(FLEETIFY_ORIGINATOR) {
        return None;
    }
    let status = thread.and_then(|thread| thread.get("status"));
    if status
        .and_then(|status| status.get("type"))
        .and_then(Value::as_str)
        == Some("notLoaded")
    {
        return None;
    }
    let cwd = text("cwd").unwrap_or_default().to_string();
    // `codex exec` runs a prompt to its end, unattended: it is no thread
    // someone has open, as Claude Code's print-mode runs aren't.
    let unattended = text("source") == Some("exec");
    Some(LiveSession {
        tool: TOOL,
        upstream_id: id.to_string(),
        surfaceable: thread.is_some() && !cwd.is_empty() && !unattended,
        cwd,
        where_: ExternalWhere::Terminal,
        state: status.map_or(ExternalState::Idle, map_state),
        pid: None,
        short_id: None,
        name: text("name").map(str::to_string),
        account_id: Some(account_id.to_string()),
        transcript: None,
        known_kind: true,
    })
}

/// What a thread is doing, from its `status`: at work while it is active,
/// waiting on the user while what it waits on is an approval or an answer
/// (`activeFlags`), and at rest otherwise (idle, a system error, a status
/// this version of Codex didn't send).
pub fn map_state(status: &Value) -> ExternalState {
    if status.get("type").and_then(Value::as_str) != Some("active") {
        return ExternalState::Idle;
    }
    let waits = status
        .get("activeFlags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|flag| matches!(flag, "waitingOnApproval" | "waitingOnUserInput"));
    if waits {
        ExternalState::NeedsYou
    } else {
        ExternalState::Working
    }
}

/// A socket whose reads and writes give up after a time that can be set
/// again before each of them.
trait Timeouts {
    fn give_up_after(&self, timeout: Duration) -> std::io::Result<()>;
}

/// The daemon's socket held to the deadline of the listing that talks on
/// it: each read or write gives up after [`IO_TIMEOUT`], or at the deadline
/// when that comes first, and none starts after it. So the talk lets go of
/// the socket by the deadline, however the daemon paces its answers, its
/// close included.
struct Bounded<S> {
    stream: S,
    deadline: Instant,
}

impl<S: Timeouts> Bounded<S> {
    /// Hold the next read or write to the time that is left.
    fn arm(&self) -> std::io::Result<()> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "the listing's time is up",
            ));
        }
        self.stream.give_up_after(left.min(IO_TIMEOUT))
    }
}

impl<S: Read + Timeouts> Read for Bounded<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.arm()?;
        self.stream.read(buf)
    }
}

impl<S: Write + Timeouts> Write for Bounded<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.arm()?;
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// The daemon's socket, connected with reads and writes that give up after
/// `timeout`. On Unix, std's own.
#[cfg(unix)]
mod uds {
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::Duration;

    use super::Timeouts;

    pub(super) fn connect(path: &Path, timeout: Duration) -> std::io::Result<UnixStream> {
        let stream = UnixStream::connect(path)?;
        stream.give_up_after(timeout)?;
        Ok(stream)
    }

    impl Timeouts for UnixStream {
        fn give_up_after(&self, timeout: Duration) -> std::io::Result<()> {
            self.set_read_timeout(Some(timeout))?;
            self.set_write_timeout(Some(timeout))
        }
    }
}

/// On Windows, which Codex's daemon listens on through AF_UNIX too, a
/// Unix-domain stream socket of Winsock's: neither std (yet) nor tokio
/// offer one there.
#[cfg(windows)]
mod uds {
    use std::io::{self, Read, Write};
    use std::path::Path;
    use std::sync::OnceLock;
    use std::time::Duration;

    use windows_sys::Win32::Networking::WinSock::{
        closesocket, connect as wsa_connect, recv, send, setsockopt, socket, WSAGetLastError,
        WSAStartup, AF_UNIX, INVALID_SOCKET, SOCKADDR, SOCKADDR_UN, SOCKET, SOCKET_ERROR,
        SOCK_STREAM, SOL_SOCKET, SO_RCVTIMEO, SO_SNDTIMEO, WSADATA,
    };

    use super::Timeouts;

    /// A connected socket, closed when dropped.
    pub(super) struct UnixStream(SOCKET);

    pub(super) fn connect(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
        start_winsock()?;
        let mut addr = SOCKADDR_UN {
            sun_family: AF_UNIX,
            sun_path: [0; 108],
        };
        let bytes = path
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path isn't UTF-8"))?
            .as_bytes();
        // The path ends with a NUL, which has to fit too.
        if bytes.len() >= addr.sun_path.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the path is too long",
            ));
        }
        for (slot, byte) in addr.sun_path.iter_mut().zip(bytes) {
            *slot = i8::from_ne_bytes([*byte]);
        }
        // SAFETY: plain values in; INVALID_SOCKET on failure, checked
        // before any use.
        let raw = unsafe { socket(i32::from(AF_UNIX), SOCK_STREAM, 0) };
        if raw == INVALID_SOCKET {
            return Err(last_error());
        }
        let stream = UnixStream(raw);
        stream.give_up_after(timeout)?;
        let len = i32::try_from(std::mem::size_of::<SOCKADDR_UN>()).unwrap_or(i32::MAX);
        // SAFETY: `addr` is a SOCKADDR_UN of `len` bytes, which lives past
        // the call.
        let done = unsafe { wsa_connect(raw, (&raw const addr).cast::<SOCKADDR>(), len) };
        if done == SOCKET_ERROR {
            return Err(last_error());
        }
        Ok(stream)
    }

    /// Start Winsock for the process, once: it is never stopped.
    fn start_winsock() -> io::Result<()> {
        static STARTED: OnceLock<i32> = OnceLock::new();
        let code = *STARTED.get_or_init(|| {
            let mut data = std::mem::MaybeUninit::<WSADATA>::zeroed();
            // SAFETY: `data` has room for the WSADATA the call fills in.
            unsafe { WSAStartup(0x0202, data.as_mut_ptr()) }
        });
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code))
        }
    }

    /// The last Winsock error of this thread.
    fn last_error() -> io::Error {
        // SAFETY: it reads this thread's last error, and nothing else.
        io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
    }

    impl UnixStream {
        /// Give a read or a write (`option`) up after `timeout`.
        fn set_timeout(&self, option: i32, timeout: Duration) -> io::Result<()> {
            let millis = u32::try_from(timeout.as_millis())
                .unwrap_or(u32::MAX)
                .max(1);
            let size = i32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
            // SAFETY: `millis` is the DWORD the option takes, `size` bytes,
            // and lives past the call.
            let done = unsafe {
                setsockopt(
                    self.0,
                    SOL_SOCKET,
                    option,
                    (&raw const millis).cast::<u8>(),
                    size,
                )
            };
            if done == SOCKET_ERROR {
                Err(last_error())
            } else {
                Ok(())
            }
        }
    }

    impl Timeouts for UnixStream {
        fn give_up_after(&self, timeout: Duration) -> io::Result<()> {
            self.set_timeout(SO_RCVTIMEO, timeout)?;
            self.set_timeout(SO_SNDTIMEO, timeout)
        }
    }

    impl Read for UnixStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let len = i32::try_from(buf.len()).unwrap_or(i32::MAX);
            // SAFETY: `buf` has room for `len` bytes, all `recv` writes.
            let read = unsafe { recv(self.0, buf.as_mut_ptr(), len, 0) };
            usize::try_from(read).map_err(|_| last_error())
        }
    }

    impl Write for UnixStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let len = i32::try_from(buf.len()).unwrap_or(i32::MAX);
            // SAFETY: `buf` holds `len` bytes, all `send` reads.
            let sent = unsafe { send(self.0, buf.as_ptr(), len, 0) };
            usize::try_from(sent).map_err(|_| last_error())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for UnixStream {
        fn drop(&mut self) {
            // SAFETY: the socket is open, and nothing uses it after this.
            unsafe { closesocket(self.0) };
        }
    }
}

/// Elsewhere there is no socket to connect to: no daemon is found.
#[cfg(not(any(unix, windows)))]
mod uds {
    use std::path::Path;
    use std::time::Duration;

    pub(super) fn connect(_path: &Path, _timeout: Duration) -> std::io::Result<std::fs::File> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }

    /// Never connected, so there is no talk to hold to a time.
    impl super::Timeouts for std::fs::File {
        fn give_up_after(&self, _timeout: Duration) -> std::io::Result<()> {
            Ok(())
        }
    }
}
