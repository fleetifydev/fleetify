//! Sessions that run in the user's terminals, surfaced as rows in Fleetify.
//!
//! Design: `docs/superpowers/specs/2026-11-27-terminal-sessions-design.md`.
//! This module holds the vocabulary the provider adapters, the poller and the
//! routers share: what "terminal-linked" means, and the shape of one live
//! session as an adapter reports it.

pub mod antigravity;
pub mod claude;
pub mod cline;
pub mod codex;
pub mod copilot;
mod files;
pub mod grok;
pub mod guard;
pub mod hermes;
mod host;
pub mod importer;
pub mod kilo;
pub mod kimi;
pub mod omp;
pub mod openclaw;
pub mod opencode;
mod own;
pub mod poller;
mod process;
pub mod qwen;
pub mod reconcile;
pub mod settings;
pub mod spawned;
mod sqlite;
pub mod transcript;

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::models::session::Session;
use crate::services::compactor::AUTO_COMPACT_THRESHOLD;

/// SQL predicate over `sessions`: the row is tied to a CLI session outside
/// Fleetify. Either the poller surfaced it (`origin`), or it is a row
/// Fleetify already had that was seen open elsewhere at least once.
/// [`is_terminal_linked`] is the same rule over a loaded row; keep them equal.
pub const TERMINAL_LINKED_SQL: &str =
    "(origin IN ('cli','claude-bg') OR external_seen_at IS NOT NULL)";

/// SQL predicate over `sessions`: the row is not terminal-linked, the rule
/// of [`TERMINAL_LINKED_SQL`] the other way round.
///
/// That one can't be put under `NOT` as it is. A row of Fleetify's own has a
/// NULL `origin`, `NULL IN (…)` is NULL, and NULL stays NULL under `NOT`: the
/// predicate would leave out every such row. The `COALESCE` makes it false.
///
/// A write only a row of Fleetify's own may take has it in its `WHERE`, so
/// that the rule holds for the row as it is when written: the poller can
/// link a row at any time, when the user opens its conversation in a
/// terminal.
pub const NOT_TERMINAL_LINKED_SQL: &str =
    "NOT (COALESCE(origin,'') IN ('cli','claude-bg') OR external_seen_at IS NOT NULL)";

/// SQL predicate over `sessions`: the user never sent to, opened or pinned
/// the row.
pub const UNTOUCHED_SQL: &str = "(adopted_at IS NULL AND viewed_at IS NULL AND pinned = 0)";

/// SQL predicate over `sessions`: Fleet may pick the row as an agent to
/// dispatch work to.
///
/// That leaves out a row that is open elsewhere right now, and a row the
/// poller surfaced that the user has not sent to from Fleetify
/// ([`is_unadopted`]).
///
/// The `COALESCE` keeps Fleetify's own rows in. Their `origin` is NULL, and
/// `NULL IN (…)` is NULL, which stays NULL under `NOT`: without it the
/// predicate would drop every one of them that nobody has sent to.
///
/// Fleet still knows of a row that is open elsewhere, apart from these and
/// read-only ([`OPEN_ELSEWHERE_SQL`]).
pub const ROSTER_ELIGIBLE_SQL: &str =
    "(external_where IS NULL AND NOT (COALESCE(origin, '') IN ('cli','claude-bg') AND adopted_at IS NULL))";

/// SQL predicate over `sessions`: the row's session is open in another app
/// right now, whatever holds it (a terminal, a background supervisor, or a
/// holder another provider's adapter reports in `external_where`).
///
/// Fleet is told of such a row so that it knows what the user has open, and
/// for nothing else ([`sessions_open_elsewhere`]). It never matches
/// [`ROSTER_ELIGIBLE_SQL`]: another process writes the session, so nothing
/// may dispatch to it, read it or message it, and the paths that would do
/// so refuse it on their own.
///
/// A caller leaves out archived rows (`archived_at IS NULL`), as the
/// roster's callers do: a row the user deleted stays open here until its
/// session closes.
pub const OPEN_ELSEWHERE_SQL: &str = "(external_where IS NOT NULL)";

/// SQL predicate over `sessions`: the poller surfaced the row, and the user
/// has not sent to it from Fleetify. [`is_unadopted`] is the same rule over
/// a loaded row; keep them equal.
///
/// The `COALESCE` makes it false, not NULL, for a row of Fleetify's own,
/// whose `origin` is NULL. So it reads the same under `NOT` and as a
/// selected value.
pub const UNADOPTED_SQL: &str =
    "(COALESCE(origin, '') IN ('cli','claude-bg') AND adopted_at IS NULL)";

/// [`TERMINAL_LINKED_SQL`] over a loaded row.
pub fn is_terminal_linked(s: &Session) -> bool {
    matches!(s.origin.as_deref(), Some("cli" | "claude-bg")) || s.external_seen_at.is_some()
}

/// A row the poller surfaced that the user has not sent to from Fleetify.
/// [`UNADOPTED_SQL`] is the same rule in SQL.
///
/// Fleetify shows such a row, but it has not taken the session on: it never
/// ran a turn on it and never told telemetry that it exists. Nothing about
/// it is reported until the user brings it into Fleetify.
pub fn is_unadopted(s: &Session) -> bool {
    matches!(s.origin.as_deref(), Some("cli" | "claude-bg")) && s.adopted_at.is_none()
}

/// Why a dispatch to an unadopted row ([`is_unadopted`]) gets no turn, for
/// a sender that relays it in words: Fleet, an @mention, a plan or delegate
/// batch, the dispatch tool.
///
/// A session that was only surfaced from a terminal is the user's own, and
/// not Fleet's to use: Fleet is told about it only while it is open
/// elsewhere, and read-only ([`OPEN_ELSEWHERE_SQL`]), and a dispatch that
/// names it all the same is turned down. It becomes part of Fleetify when
/// the user sends to it themselves, which is what the reason says to do.
pub fn unadopted_reason(title: &str) -> String {
    format!("{title} isn't part of Fleetify yet. Open it and send a message first.")
}

/// What the user is told when a terminal-linked row refuses Clear, or a move
/// to another provider, folder or account.
pub const LINKED_REFUSAL: &str =
    "This session mirrors a CLI conversation. Start a new session instead.";

/// What the user is told when they ask Fleetify to compact a terminal-linked
/// row.
pub const COMPACTION_REFUSAL: &str = "Claude Code compacts this session itself.";

/// What the user is told when they ask for Enhance on a terminal-linked row:
/// its prompt would go into the CLI conversation the row mirrors. The
/// renderer turns Enhance off there, with the same words
/// (`ENHANCE_UNAVAILABLE` in `ui/src/lib/cli-sessions.ts`).
pub const ENHANCE_REFUSAL: &str = "Enhance isn't available for a session from a terminal.";

/// Why Fleetify sets up no git repo in the folder of a terminal-linked row
/// ([`is_terminal_linked_folder`]).
pub const LINKED_FOLDER_REFUSAL: &str =
    "A session that runs in a terminal uses this folder. Fleetify doesn't set up git in it.";

/// Whether `folder` is the folder of a terminal-linked row of `pool`,
/// however the two spell it (`folder_key`).
///
/// Such a folder is one the user works in from a terminal: a home or data
/// folder as likely as a project, and not one they picked in Fleetify. So
/// Fleetify changes nothing in it on its own. It never makes it a git repo
/// (`worktree::ensure_git_repo`: `git init`, a `.gitignore`, `git add .`, a
/// first commit), which is what opening a session does for a folder picked
/// in Fleetify.
///
/// Any terminal-linked row counts, an archived one too: the folder is no
/// more Fleetify's once its row is out of sight.
pub async fn linked_folder_in(pool: &SqlitePool, folder: &str) -> anyhow::Result<bool> {
    if folder.is_empty() {
        return Ok(false);
    }
    // Safe: only a constant is formatted in.
    let folders: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT DISTINCT project_path FROM sessions \
         WHERE {TERMINAL_LINKED_SQL} AND project_path != ''"
    )))
    .fetch_all(pool)
    .await?;
    if folders.is_empty() {
        return Ok(false);
    }
    // The folders that exist are resolved on disk.
    let folder = folder.to_string();
    let linked = tokio::task::spawn_blocking(move || {
        let asked = folder_key(&folder);
        folders.iter().any(|linked| folder_key(linked) == asked)
    })
    .await?;
    Ok(linked)
}

/// `folder` in the form that two spellings of one folder share, to compare
/// folders by. What a row stores stays as it is: Claude Code names its
/// project folders after the folder exactly as the CLI reports it.
///
/// - A folder that exists is resolved the way the disk resolves it
///   (`fleetify_core::canonicalize_or_keep`): links lead to their folder,
///   and on Windows the case is the one on disk.
/// - `\` becomes `/`, and the separators it ends in are dropped.
/// - On Windows and macOS, whose file systems ignore case by default, case
///   doesn't count. On Linux it makes another folder.
///
/// This reads the disk: call it from a blocking task.
fn folder_key(folder: &str) -> String {
    let resolved = fleetify_core::canonicalize_or_keep(std::path::Path::new(folder));
    let unified = resolved.to_string_lossy().replace('\\', "/");
    let trimmed = unified.trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        trimmed.to_lowercase()
    } else {
        trimmed.to_string()
    }
}

/// [`linked_folder_in`] for the database the running backend has
/// ([`attach_pool`]), for a caller that has no handle on it: the app's
/// shell, which is asked for the git setup by folder alone.
///
/// - Without a backend there are no sessions, so no folder is one's.
/// - When the database can't be asked, the answer is yes. What depends on
///   it is something Fleetify can do without, and must not do to the wrong
///   folder.
pub async fn is_terminal_linked_folder(folder: &str) -> bool {
    let pool = BACKEND_POOL
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let Some(pool) = pool else {
        return false;
    };
    linked_folder_in(&pool, folder).await.unwrap_or_else(|e| {
        tracing::warn!("could not tell whether a folder is a terminal session's: {e:#}");
        true
    })
}

/// Give [`is_terminal_linked_folder`] the database to ask. `serve` calls it
/// once the database is open.
pub fn attach_pool(pool: &SqlitePool) {
    *BACKEND_POOL.write().unwrap_or_else(|p| p.into_inner()) = Some(pool.clone());
}

/// Forget the database [`attach_pool`] gave. The backend attaches its own
/// once and keeps it; this is for a test in another crate that attached one
/// and must not leave it to the tests after it.
///
/// Only tests have it: this crate's, and those of a crate that turns on the
/// `test-util` feature from its `[dev-dependencies]`. A normal build has
/// nothing that could take the backend's database away from the folder
/// check.
#[cfg(any(test, feature = "test-util"))]
pub fn detach_pool() {
    *BACKEND_POOL.write().unwrap_or_else(|p| p.into_inner()) = None;
}

/// The running backend's database, for [`is_terminal_linked_folder`].
static BACKEND_POOL: std::sync::RwLock<Option<SqlitePool>> = std::sync::RwLock::new(None);

/// What a patch may do to a row ([`linked_row_patch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkedPatch {
    /// Apply all of it.
    Allow,
    /// Apply none of it: it moves the row to another provider, folder or
    /// account.
    Refuse,
    /// Apply it without its `claude_session_id`.
    IgnoreUpstream,
}

/// Whether a patch may be applied to `s`, going by what it does to the
/// columns that tie a row to a CLI conversation.
///
/// A terminal-linked row mirrors one CLI conversation, and the way from the
/// terminal to Fleetify and back works only while the row names that
/// conversation and can find it. So on such a row:
///
/// - A patch can't move it to another provider.
/// - A patch can't move it to another folder or account. Claude Code keeps
///   a conversation under the folder and the account it was started in and
///   looks for it nowhere else, so every later turn would fail.
/// - A patch can neither clear its upstream id nor put another in its
///   place.
///
/// Any other row takes every patch.
///
/// Each `new_*` is `None` where the patch leaves the column alone, and a
/// value the row already has changes nothing. `new_upstream` is `Some(None)`
/// where the patch clears the id. `new_project_path` is the folder as it
/// would be stored.
pub fn linked_row_patch(
    s: &Session,
    new_tool: Option<&str>,
    new_upstream: Option<Option<&str>>,
    new_project_path: Option<&str>,
    new_account_id: Option<&str>,
) -> LinkedPatch {
    if !is_terminal_linked(s) {
        return LinkedPatch::Allow;
    }
    let moves = new_tool.is_some_and(|tool| tool != s.tool)
        || new_project_path.is_some_and(|folder| folder != s.project_path)
        || new_account_id.is_some_and(|account| Some(account) != s.account_id.as_deref());
    if moves {
        return LinkedPatch::Refuse;
    }
    if new_upstream.is_some_and(|upstream| upstream != s.claude_session_id.as_deref()) {
        return LinkedPatch::IgnoreUpstream;
    }
    LinkedPatch::Allow
}

/// Whether Fleetify compacts a session before its next turn.
///
/// - `fill` is how full the model's context is, from 0.0 to 1.0. It is `None`
///   when that isn't known. It has to be full ([`context_is_full`]).
/// - `compactable` says the conversation is long enough to compact.
/// - `reseed_pending` says an earlier compaction still waits for its turn.
///
/// Fleetify never compacts a terminal-linked row. Its compaction drops the
/// upstream id, so that the next turn starts a new CLI conversation, and the
/// row has to stay on the one it mirrors. Claude Code compacts that
/// conversation itself.
pub fn should_auto_compact(
    fill: Option<f64>,
    compactable: bool,
    reseed_pending: bool,
    terminal_linked: bool,
) -> bool {
    !terminal_linked && !reseed_pending && compactable && context_is_full(fill)
}

/// Whether a model's context is full enough to compact before the next
/// turn: `fill`, from 0.0 to 1.0, is known and at least
/// `AUTO_COMPACT_THRESHOLD`. Part of the rule of [`should_auto_compact`],
/// and what its caller asks before the dearer question of whether the
/// conversation is long enough.
pub fn context_is_full(fill: Option<f64>) -> bool {
    fill.is_some_and(|fill| fill >= f64::from(AUTO_COMPACT_THRESHOLD))
}

/// Why Fleetify won't compact `s` when the user asks it to. `None` when it
/// will.
pub fn compaction_refusal(s: &Session) -> Option<&'static str> {
    is_terminal_linked(s).then_some(COMPACTION_REFUSAL)
}

/// Store the upstream id that a turn Fleetify ran on a row reported.
///
/// A terminal-linked row that already has an id keeps it, whatever the turn
/// reported. A turn can come back with another id than the one it resumed:
/// the CLI forked the conversation, or a row set to Auto was routed to
/// another provider, whose id lands in the same column. Storing that would
/// point the row at a conversation no terminal has.
pub async fn store_turn_upstream(
    pool: &SqlitePool,
    session_id: &str,
    reported: &str,
) -> Result<(), sqlx::Error> {
    // One statement, so the rule is applied to the row as it is now: a turn
    // can run for minutes, and the row may have been found open in a
    // terminal since the turn's copy of it was read.
    // Safe: only a constant is formatted in; every value is bound.
    let held: Option<Option<String>> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET claude_session_id = CASE \
         WHEN {TERMINAL_LINKED_SQL} AND claude_session_id IS NOT NULL THEN claude_session_id \
         ELSE ? END \
         WHERE id = ? RETURNING claude_session_id"
    )))
    .bind(reported)
    .bind(session_id)
    .fetch_optional(pool)
    .await?;
    if let Some(kept) = held.flatten().filter(|held| held != reported) {
        tracing::debug!(
            session = %session_id,
            kept = %kept,
            reported = %reported,
            "a terminal-linked session stays on its CLI conversation: \
             the id its turn reported is not stored"
        );
    }
    Ok(())
}

/// Who holds a session that is open outside Fleetify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalWhere {
    /// A CLI running in one of the user's terminals.
    Terminal,
    /// The CLI's background supervisor.
    Background,
}

impl ExternalWhere {
    /// The value stored in `sessions.external_where`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Background => "background",
        }
    }
}

/// What a session is doing while it is open outside Fleetify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalState {
    Working,
    /// Waiting at its prompt.
    Idle,
    /// Waiting for an approval or an answer in the terminal.
    NeedsYou,
}

impl ExternalState {
    /// The value stored in `sessions.external_state`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::NeedsYou => "needs_you",
        }
    }

    /// The state a value of `sessions.external_state` stands for: the
    /// opposite of [`as_str`](Self::as_str). `None` for a value no adapter
    /// writes.
    pub fn from_stored(value: &str) -> Option<Self> {
        match value {
            "working" => Some(Self::Working),
            "idle" => Some(Self::Idle),
            "needs_you" => Some(Self::NeedsYou),
            _ => None,
        }
    }

    /// What the session is doing, in the word Fleet is told: `working`,
    /// `waiting` (for an approval or an answer in the other app) or `idle`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::NeedsYou => "waiting",
        }
    }
}

/// [`ExternalState::label`] for a stored `sessions.external_state`. A row
/// that says where it is open but not what it does there counts as idle, as
/// the renderer shows it (`externalStatusCell` in
/// `ui/src/lib/cli-sessions.ts`), and so does a value no adapter writes.
pub fn external_state_label(stored: Option<&str>) -> &'static str {
    stored
        .and_then(ExternalState::from_stored)
        .unwrap_or(ExternalState::Idle)
        .label()
}

/// One session that is open in another app right now
/// ([`OPEN_ELSEWHERE_SQL`]), as Fleet is told of it: by
/// [`sessions_open_elsewhere`], and in `elsewhere` of a message to Fleet
/// ([`crate::intelligence::FleetTurn`]).
///
/// It is there for Fleet to know about, read-only. Another process writes
/// the session: nothing may dispatch to it, read its conversation or
/// message it, and it is never one of the sessions Fleet may use
/// ([`ROSTER_ELIGIBLE_SQL`]). The dispatch, send and read paths refuse it
/// on their own, whatever Fleet asks.
///
/// Nothing in it is particular to one provider: a row any adapter marks
/// open is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionElsewhere {
    /// The row's ID, to tell the session apart, never to address it.
    pub id: String,
    /// The provider, as in `sessions.tool`.
    pub tool: String,
    /// The session's title. Text someone else chose, which goes into
    /// Fleet's prompt: [`sessions_open_elsewhere`] gives it with its double
    /// brackets neutralised (`services::brackets::neutralize`), and the
    /// renderer sends it as it is, as it sends the roster's titles.
    pub title: String,
    /// The folder it runs in, as stored. Empty when it isn't known.
    #[serde(default)]
    pub project_path: String,
    /// What it is doing there ([`external_state_label`]): `working`,
    /// `waiting` or `idle`.
    pub state: String,
    /// What holds it, as `sessions.external_where` says: `terminal` or
    /// `background` today, and what any other adapter writes there.
    pub where_open: String,
    /// When it was last active, as far as Fleetify knows (RFC 3339). `None`
    /// when that isn't known.
    #[serde(default)]
    pub last_activity: Option<String>,
}

/// The most sessions [`sessions_open_elsewhere`] gives.
const ELSEWHERE_MAX: i64 = 50;

/// What [`sessions_open_elsewhere`] reads of a row.
#[derive(sqlx::FromRow)]
struct ElsewhereRow {
    id: String,
    tool: String,
    title: String,
    project_path: String,
    external_state: Option<String>,
    external_where: String,
    last_activity: Option<String>,
}

/// The sessions that are open in another app right now ([`OPEN_ELSEWHERE_SQL`]),
/// most recently active first, for Fleet to know about.
///
/// Read-only awareness: Fleet may say what the user has open elsewhere, and
/// nothing may dispatch to, read or message any of these sessions while
/// another process writes it. None of them is in the roster Fleet picks its
/// agents from ([`ROSTER_ELIGIBLE_SQL`]), and the dispatch, send and read
/// paths refuse them on their own.
///
/// - The rows are those of `user_id`'s own session list: theirs, and those
///   nobody owns yet, as a row the poller makes stays until that list
///   claims it. Without an owner (a build without sign-in), only the rows
///   with none.
/// - An archived row is left out, as the roster leaves it out: that is also
///   what the user's Delete of a row from a terminal leaves.
/// - Last activity is the row's newest message, which for a session another
///   app writes is what the mirror copied from it; else when Fleetify last
///   ran a turn on it, else when the row was made. The renderer reckons it
///   the same way from the session list's `last_message_at`
///   (`sessionsElsewhere` in `ui/src/lib/cli-sessions.ts`); keep them equal.
/// - None at all while "Sessions in other apps" or "Fleet can see them" is
///   off, or can't be read ([`settings::fleet_sees_elsewhere`]).
pub async fn sessions_open_elsewhere(
    pool: &SqlitePool,
    user_id: Option<&str>,
) -> Result<Vec<SessionElsewhere>, sqlx::Error> {
    if !settings::fleet_sees_elsewhere(pool).await {
        return Ok(Vec::new());
    }
    let owner = if user_id.is_some() {
        "(user_id = ? OR user_id IS NULL)"
    } else {
        "user_id IS NULL"
    };
    let sql = format!(
        "SELECT id, tool, title, project_path, external_state, external_where, \
         COALESCE((SELECT MAX(m.timestamp) FROM messages m WHERE m.session_id = sessions.id), \
                  last_accessed, created_at) AS last_activity \
         FROM sessions WHERE {owner} AND archived_at IS NULL AND {OPEN_ELSEWHERE_SQL} \
         ORDER BY last_activity DESC, id LIMIT {ELSEWHERE_MAX}"
    );
    // Safe: only constants are formatted in; every value is bound.
    let mut query = sqlx::query_as::<_, ElsewhereRow>(sqlx::AssertSqlSafe(sql));
    if let Some(uid) = user_id {
        query = query.bind(uid);
    }
    let rows = query.fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|row| SessionElsewhere {
            id: row.id,
            tool: row.tool,
            title: crate::services::brackets::neutralize(&row.title),
            project_path: row.project_path,
            state: external_state_label(row.external_state.as_deref()).to_string(),
            where_open: row.external_where,
            last_activity: row.last_activity,
        })
        .collect())
}

/// One session open outside Fleetify, as a provider adapter reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSession {
    /// The provider, as in `sessions.tool`.
    pub tool: &'static str,
    /// The provider's own id for the conversation.
    pub upstream_id: String,
    pub cwd: String,
    pub where_: ExternalWhere,
    pub state: ExternalState,
    pub pid: Option<i64>,
    pub short_id: Option<String>,
    pub name: Option<String>,
    /// The account the session runs under, as in `sessions.account_id`. The
    /// Claude adapter names every account, System too (`"system"`): a row
    /// without an account follows the user's main account instead.
    pub account_id: Option<String>,
    /// The transcript file on disk, where the adapter's live listing found
    /// one in the place a turn of Fleetify's would resume it from. `None`
    /// says nothing about whether the session is open: it has no
    /// transcript yet, or the file is kept somewhere else. A parser of the
    /// provider's listing output alone leaves it `None` too.
    pub transcript: Option<PathBuf>,
    /// Whether the adapter knows what kind of holder the entry is: a CLI in
    /// a terminal, or the background supervisor. One of a kind it has no
    /// name for (a future IDE or remote holder, say) counts as held by a
    /// terminal in `where_`, but Fleetify can't make it let go: the user has
    /// to close it.
    pub known_kind: bool,
    /// Whether a row may be made for the session: the adapter knows what
    /// holds it and the folder it runs in. An entry of a kind the adapter
    /// has no name for, or one that gives no folder, is in the listing all
    /// the same, as held by a terminal and with `cwd` empty where it gave
    /// none: it is open, and the guard and the closing of rows go by that.
    /// Only no row is made of it ([`reconcile`]).
    pub surfaceable: bool,
}

/// A provider adapter: what lists the sessions of one provider that are
/// open outside Fleetify ([`ADAPTERS`]).
pub struct Adapter {
    /// The provider, as in `sessions.tool`. Its switch in Settings goes by
    /// it (`settings::provider_flag_key`).
    pub tool: &'static str,
    /// The provider's name, as Settings shows it.
    pub label: &'static str,
    list: fn(&SqlitePool) -> BoxFuture<'_, Vec<AccountListing>>,
}

impl Adapter {
    /// What is open under each of the provider's accounts.
    pub async fn list_live(&self, pool: &SqlitePool) -> Vec<AccountListing> {
        (self.list)(pool).await
    }
}

/// The provider adapters this backend has, in the order Settings lists
/// their switches. Another provider's adapter is one more entry: the poller
/// lists it while its switch is on, and Settings shows the switch.
///
/// For Claude Code the send guard doesn't go by this list or by the
/// switches (`guard::check`): it takes the listing afresh before each turn,
/// and a session open elsewhere is refused a turn whatever Settings says.
/// For the other providers it goes by what the poller last found, which
/// their rows hold, while their switches are on (`guard::held_elsewhere`).
pub const ADAPTERS: &[Adapter] = &[
    Adapter {
        tool: claude::TOOL,
        label: claude::LABEL,
        list: list_claude,
    },
    Adapter {
        tool: codex::TOOL,
        label: codex::LABEL,
        list: list_codex,
    },
    Adapter {
        tool: opencode::TOOL,
        label: opencode::LABEL,
        list: list_opencode,
    },
    Adapter {
        tool: grok::TOOL,
        label: grok::LABEL,
        list: list_grok,
    },
    Adapter {
        tool: antigravity::TOOL,
        label: antigravity::LABEL,
        list: list_antigravity,
    },
    Adapter {
        tool: kimi::TOOL,
        label: kimi::LABEL,
        list: list_kimi,
    },
    Adapter {
        tool: qwen::TOOL,
        label: qwen::LABEL,
        list: list_qwen,
    },
    Adapter {
        tool: cline::TOOL,
        label: cline::LABEL,
        list: list_cline,
    },
    Adapter {
        tool: hermes::TOOL,
        label: hermes::LABEL,
        list: list_hermes,
    },
    Adapter {
        tool: openclaw::TOOL,
        label: openclaw::LABEL,
        list: list_openclaw,
    },
    Adapter {
        tool: copilot::TOOL,
        label: copilot::LABEL,
        list: list_copilot,
    },
    Adapter {
        tool: kilo::TOOL,
        label: kilo::LABEL,
        list: list_kilo,
    },
    Adapter {
        tool: omp::TOOL,
        label: omp::LABEL,
        list: list_omp,
    },
];

/// The adapter of provider `tool`, if the backend has one.
pub fn adapter(tool: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|adapter| adapter.tool == tool)
}

fn list_claude(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(claude::list_live(pool))
}

fn list_codex(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(codex::list_live(pool))
}

fn list_opencode(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(opencode::list_live(pool))
}

fn list_grok(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(grok::list_live(pool))
}

fn list_antigravity(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(antigravity::list_live(pool))
}

fn list_kimi(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(kimi::list_live(pool))
}

fn list_qwen(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(qwen::list_live(pool))
}

fn list_cline(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(cline::list_live(pool))
}

fn list_hermes(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(hermes::list_live(pool))
}

fn list_openclaw(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(openclaw::list_live(pool))
}

fn list_copilot(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(copilot::list_live(pool))
}

fn list_kilo(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(kilo::list_live(pool))
}

fn list_omp(pool: &SqlitePool) -> BoxFuture<'_, Vec<AccountListing>> {
    Box::pin(omp::list_live(pool))
}

/// `work`, run on the blocking pool: it reads the disk. An error when it
/// could not be finished (it panicked).
async fn off_runtime<T, W>(work: W) -> Result<T, String>
where
    T: Send + 'static,
    W: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("the listing's work on the disk could not be finished: {e}"))
}

/// How long the listing of a provider whose adapter reads its files and
/// databases may take ([`bounded`]).
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// `listing`, provider `tool`'s read of its files and databases, run as a
/// task of its own, which this waits for until [`LIST_TIMEOUT`]
/// ([`within`]).
async fn bounded<T, F>(tool: &'static str, listing: F) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    within(tool, "listing", LIST_TIMEOUT, listing).await
}

/// `work`, a read of a provider's files or databases, run as a task of its
/// own, which this waits for until `deadline`. `key` tells this work from
/// any other in [`Overdue`], and `what` names it in an error.
///
/// A read the system holds up (a home on a network share that stopped
/// answering, say) can't be stopped from here, and SQLite doesn't give up
/// on a step it has started. So on the deadline the work fails, and its
/// task goes on until its reads end and it has closed what it opened.
/// Until then no other run of it starts: each fails at once ([`Overdue`]).
/// So a stuck read holds up neither the round, which waits for every
/// provider, nor more than the task stuck on it.
async fn within<T, F>(
    key: &'static str,
    what: &str,
    deadline: Duration,
    work: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    let late = || format!("took longer than {} s", deadline.as_secs());
    if Overdue::of(key) {
        return Err(format!("the last {what} {} and hasn't ended yet", late()));
    }
    let mut task = tokio::spawn(work);
    match tokio::time::timeout(deadline, &mut task).await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => Err(format!("the {what} could not be finished: {e}")),
        Err(_) => {
            let overdue = Overdue::start(key);
            tokio::spawn(async move {
                let _ = task.await;
                drop(overdue);
            });
            Err(format!("the {what} {}", late()))
        }
    }
}

/// How many runs of each work ran past their deadline and haven't ended
/// yet ([`within`]), by the work's key.
static OVERDUE: Mutex<BTreeMap<&'static str, usize>> = Mutex::new(BTreeMap::new());

/// A run of some work that ran past its deadline, from then until its task
/// ends, a panic included.
struct Overdue(&'static str);

impl Overdue {
    /// Whether a run of the work `key` ran past its deadline and hasn't
    /// ended.
    fn of(key: &str) -> bool {
        overdue().contains_key(key)
    }

    /// A run of the work `key` that just ran past its deadline.
    fn start(key: &'static str) -> Self {
        *overdue().entry(key).or_insert(0) += 1;
        Self(key)
    }
}

impl Drop for Overdue {
    fn drop(&mut self) {
        let mut overdue = overdue();
        if let Some(count) = overdue.get_mut(self.0) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                overdue.remove(self.0);
            }
        }
    }
}

/// [`OVERDUE`]. A panic while it was held leaves it as usable as before:
/// nothing that changes it can panic halfway.
fn overdue() -> MutexGuard<'static, BTreeMap<&'static str, usize>> {
    OVERDUE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What one account's listing returned.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountListing {
    pub account_id: Option<String>,
    /// What is open under the account. An error when the listing could not
    /// be read, so what is open there is unknown: that is not the same as an
    /// empty list, which says nothing is open. The error says why, in words:
    /// what the poller says when an account's listing starts to fail
    /// ([`poller`]).
    pub sessions: Result<Vec<LiveSession>, String>,
}

/// What the adapters answered in one pass of the listing loop: every
/// account's listing, each with the provider whose adapter made it.
///
/// One provider's listing says nothing about another provider's sessions.
/// So a row is closed on the word of its own provider's listings alone
/// (`reconcile::reconcile_round`), and an adapter whose listing fails
/// leaves the other providers' rows to theirs.
#[derive(Debug, Clone, Default)]
pub struct Round {
    listings: Vec<AccountListing>,
    providers: Vec<RoundProvider>,
}

/// Where one provider's listings are in a [`Round`].
#[derive(Debug, Clone)]
struct RoundProvider {
    tool: &'static str,
    label: &'static str,
    listings: std::ops::Range<usize>,
}

impl Round {
    /// Add what the adapter of provider `tool`, named `label`, listed.
    pub fn push(&mut self, tool: &'static str, label: &'static str, listings: Vec<AccountListing>) {
        let start = self.listings.len();
        self.listings.extend(listings);
        self.providers.push(RoundProvider {
            tool,
            label,
            listings: start..self.listings.len(),
        });
    }

    /// Every listing of the round, provider after provider.
    pub fn listings(&self) -> &[AccountListing] {
        &self.listings
    }

    /// The listings of provider `tool`. `None` when the round has none of
    /// its own: its adapter wasn't asked, or the backend has none.
    pub fn of(&self, tool: &str) -> Option<&[AccountListing]> {
        self.providers
            .iter()
            .find(|provider| provider.tool == tool)
            .map(|provider| &self.listings[provider.listings.clone()])
    }

    /// Each provider of the round, with its name and its listings.
    pub fn providers(
        &self,
    ) -> impl Iterator<Item = (&'static str, &'static str, &[AccountListing])> + '_ {
        self.providers.iter().map(|provider| {
            (
                provider.tool,
                provider.label,
                &self.listings[provider.listings.clone()],
            )
        })
    }
}

/// The listings of Claude Code alone, as the poller's tests hand them to a
/// pass of the listing loop.
#[cfg(test)]
impl From<Vec<AccountListing>> for Round {
    fn from(listings: Vec<AccountListing>) -> Self {
        let mut round = Self::default();
        round.push(claude::TOOL, claude::LABEL, listings);
        round
    }
}

#[cfg(test)]
mod tests;
