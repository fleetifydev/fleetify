//! The OpenCode adapter: which OpenCode sessions are at work, or waiting on
//! the user, in the background service the user's OpenCode runs them in.
//!
//! OpenCode's terminal UI runs its sessions in a background service
//! (`opencode serve --service`), which registers itself in
//! `~/.local/state/opencode/service.json` (`$XDG_STATE_HOME/opencode/`
//! where that is set) with its URL, its process and a password (checked
//! against opencode 2.4.5). The adapter asks that service, over the
//! loopback and with that password:
//!
//! - `GET /api/session/active`: the sessions at work.
//! - `GET /api/permission/request` and `GET /api/form`, for each folder those
//!   sessions work in: the ones among them that wait on a permission or an
//!   answer.
//! - `GET /api/session/{id}`: the folder and the title of each.
//!
//! A session at rest in a terminal isn't among them. It is open there all
//! the same, and this adapter can't tell.
//!
//! The registration counts only while its process runs and started no
//! later than the file was written ([`process::started_by`]): a service
//! that ended leaves the file behind, and the password then goes to no
//! process that took the port since. Each request has a short timeout, and
//! the whole listing a deadline ([`LIST_TIMEOUT`]). No message of a session
//! is asked for, and the password is never logged.
//!
//! Fleetify's own sessions (`opencode acp`) run in a server of their own,
//! which this service doesn't see. One it did see would be left out by the
//! id its row keeps.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use serde_json::Value;
use sqlx::SqlitePool;

use super::{
    off_runtime, own, process, spawned, AccountListing, ExternalState, ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "opencode";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "OpenCode";

/// How long one request to the service may take.
const REQUEST_TIMEOUT: Duration = Duration::from_millis(1500);

/// How long a whole listing may take. Its requests go one after another, a
/// few per session at work, and a pass of the poller waits for every
/// provider's listing before it brings any row in line: a service that
/// answers each request slowly, but in time, would hold up the closing of
/// every other provider's rows. A listing that runs past it is unknown.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// The user name the service takes its password with.
const USER: &str = "opencode";

/// What is open under the System account, the one listing: the service of
/// the user's own OpenCode registers in the home folder. An account added
/// in Fleetify is a home of Fleetify's own, which only Fleetify's runs
/// use. A listing that fails, or takes longer than [`LIST_TIMEOUT`], says
/// why, at debug level: the poller says it louder when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    // On the deadline the requests in flight are dropped with the listing.
    let listing = async {
        let sessions = open_sessions(&registration_path()).await?;
        own::leave_out(pool, sessions, since).await
    };
    let sessions = tokio::time::timeout(LIST_TIMEOUT, listing)
        .await
        .unwrap_or_else(|_| {
            Err(format!(
                "listing OpenCode's sessions took longer than {} s",
                LIST_TIMEOUT.as_secs()
            ))
        });
    if let Err(why) = &sessions {
        tracing::debug!("a listing of OpenCode's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where the background service registers itself: `opencode/service.json`
/// in `$XDG_STATE_HOME`, or in `~/.local/state` where that isn't set, on
/// every system.
fn registration_path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| fleetify_core::user_home().join(".local").join("state"))
        .join("opencode")
        .join("service.json")
}

/// The service, as it registered itself.
struct Service {
    url: String,
    password: String,
}

/// The service registered at `path`, when one runs there. `None` when none
/// is registered, the registration isn't what this version of OpenCode
/// writes, its URL isn't on this machine, or the process that wrote it no
/// longer runs. An error when the file is there and can't be read.
fn registered_service(path: &Path) -> Result<Option<Service>, String> {
    let unreadable =
        |e: std::io::Error| format!("could not read OpenCode's service registration: {e}");
    let (bytes, written) = match std::fs::read(path) {
        Ok(bytes) => (
            bytes,
            std::fs::metadata(path).and_then(|meta| meta.modified()),
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(e)),
    };
    let written: SystemTime = written.map_err(unreadable)?;
    let Ok(registration) = serde_json::from_slice::<Value>(&bytes) else {
        tracing::debug!("OpenCode's service registration isn't one this version reads");
        return Ok(None);
    };
    let text = |key: &str| {
        registration
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let (Some(url), Some(password), Some(pid)) = (
        text("url"),
        text("password"),
        registration.get("pid").and_then(Value::as_i64),
    ) else {
        tracing::debug!("OpenCode's service registration lacks what this version reads");
        return Ok(None);
    };
    if !fleetify_core::loopback::is_loopback_url(&url) {
        tracing::debug!("OpenCode's service registration names a URL off this machine");
        return Ok(None);
    }
    if !process::started_by(pid, written) {
        return Ok(None);
    }
    Ok(Some(Service {
        url: url.trim_end_matches('/').to_string(),
        password,
    }))
}

/// The client for the service: no proxy, as for every service on this
/// machine, and no redirect followed, so that every request stays with the
/// address the registration was checked for: a redirect is an answer that
/// isn't the service's. `None` when it can't be built.
fn client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            fleetify_core::loopback::http_client_builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .build()
                .ok()
        })
        .as_ref()
}

/// What a request to the service came to.
enum Answer {
    /// It answered with this body.
    Body(Value),
    /// What answered isn't the service this reads: no one listens, it
    /// refuses the password, or it doesn't know the route.
    NotTheService,
    /// It answered success with a body that isn't JSON this reads (cut off,
    /// say): what it meant to say is unknown.
    Unreadable,
}

/// `GET {path}` on `service`, with `query`. An error when the service may
/// be there but didn't answer: it took too long, or failed on its side.
async fn get(service: &Service, path: &str, query: &[(&str, &str)]) -> Result<Answer, String> {
    let client =
        client().ok_or_else(|| "could not build a client for OpenCode's service".to_string())?;
    let sent = client
        .get(format!("{}{path}", service.url))
        .query(query)
        .basic_auth(USER, Some(&service.password))
        .send()
        .await;
    let response = match sent {
        Ok(response) => response,
        Err(e) if e.is_connect() => return Ok(Answer::NotTheService),
        Err(e) if e.is_timeout() => {
            return Err(format!(
                "OpenCode's service took longer than {REQUEST_TIMEOUT:?}"
            ))
        }
        Err(e) => return Err(format!("could not reach OpenCode's service: {e}")),
    };
    let status = response.status();
    if status.is_server_error() {
        return Err(format!("OpenCode's service answered {status}"));
    }
    if !status.is_success() {
        return Ok(Answer::NotTheService);
    }
    Ok(match response.json::<Value>().await {
        Ok(body) => Answer::Body(body),
        Err(e) if e.is_timeout() => {
            return Err(format!(
                "OpenCode's service took longer than {REQUEST_TIMEOUT:?}"
            ))
        }
        Err(_) => Answer::Unreadable,
    })
}

/// The sessions at work or waiting in the service registered at
/// `registration`. Nothing when no service runs, or it isn't one this
/// version of OpenCode is. An error when the registration can't be read,
/// or the service may be there and didn't say which of its sessions are at
/// work: what is open is unknown then.
async fn open_sessions(registration: &Path) -> Result<Vec<LiveSession>, String> {
    let path = registration.to_path_buf();
    let Some(service) = off_runtime(move || registered_service(&path)).await?? else {
        return Ok(Vec::new());
    };
    let active = match get(&service, "/api/session/active", &[]).await? {
        Answer::Body(active) => active,
        Answer::NotTheService => return Ok(Vec::new()),
        // A success this can't read leaves which sessions are at work unknown.
        Answer::Unreadable => {
            return Err("OpenCode's active sessions aren't JSON this reads".to_string())
        }
    };
    // The sessions at work are the keys of `data`. An answer without that
    // map leaves which they are unknown; an empty one says none is.
    let Some(active) = active.get("data").and_then(Value::as_object) else {
        return Err("OpenCode's active sessions aren't a map this version reads".to_string());
    };
    let mut open = Vec::new();
    for id in active.keys().filter(|id| is_session_id(id)) {
        // A session whose information can't be read is at work all the
        // same: it is listed without a folder, so its row stays open and
        // none is made of it.
        let info = match get(&service, &format!("/api/session/{id}"), &[]).await? {
            Answer::Body(info) => info,
            Answer::NotTheService | Answer::Unreadable => Value::Null,
        };
        // A session another one spawned (a subagent's) works for that one.
        if info.get("parentID").is_some_and(|parent| !parent.is_null()) {
            continue;
        }
        open.push((id.clone(), info));
    }
    let folders: BTreeSet<String> = open
        .iter()
        .filter_map(|(_, info)| folder_of(info))
        .collect();
    let waiting = waiting_in(&service, &folders).await;
    Ok(open
        .into_iter()
        .map(|(id, info)| {
            let state = if waiting.contains(&id) {
                ExternalState::NeedsYou
            } else {
                ExternalState::Working
            };
            live_session(id, &info, state)
        })
        .collect())
}

/// Whether `id` can be a session OpenCode names (`ses_…`), and so one
/// segment of a path.
fn is_session_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The folder a session works in, as its information gives it.
fn folder_of(info: &Value) -> Option<String> {
    info.get("location")
        .and_then(|location| location.get("directory"))
        .and_then(Value::as_str)
        .filter(|folder| !folder.is_empty())
        .map(str::to_string)
}

/// The sessions that wait on a permission or an answer in any of
/// `folders`: the service lists both per folder. One whose list can't be
/// read waits on nothing as far as this knows: it is at work all the same.
async fn waiting_in(service: &Service, folders: &BTreeSet<String>) -> BTreeSet<String> {
    let mut waiting = BTreeSet::new();
    for folder in folders {
        for path in ["/api/permission/request", "/api/form"] {
            match get(service, path, &[("location[directory]", folder.as_str())]).await {
                Ok(Answer::Body(body)) => waiting.extend(
                    body.get("data")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|request| request.get("sessionID").and_then(Value::as_str))
                        .map(str::to_string),
                ),
                Ok(Answer::NotTheService | Answer::Unreadable) => {}
                Err(why) => {
                    tracing::debug!(
                        "could not tell which OpenCode sessions wait on the user: {why}"
                    )
                }
            }
        }
    }
    waiting
}

/// Session `id`, doing `state` in the service, as its information
/// describes it. A row may be made of it once it gives a folder.
fn live_session(id: String, info: &Value, state: ExternalState) -> LiveSession {
    let cwd = folder_of(info).unwrap_or_default();
    LiveSession {
        tool: TOOL,
        upstream_id: id,
        surfaceable: !cwd.is_empty(),
        cwd,
        where_: ExternalWhere::Terminal,
        state,
        pid: None,
        short_id: None,
        name: info
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_string),
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: true,
    }
}
