//! Sessions that run in the user's terminals, surfaced as rows in Fleetify.
//!
//! Design: `docs/superpowers/specs/2026-11-27-terminal-sessions-design.md`.
//! This module holds the vocabulary the provider adapters, the poller and the
//! routers share: what "terminal-linked" means, and the shape of one live
//! session as an adapter reports it.

pub mod claude;
pub mod guard;
pub mod importer;
pub mod poller;
pub mod reconcile;
pub mod spawned;
pub mod transcript;

use std::path::PathBuf;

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
pub const ROSTER_ELIGIBLE_SQL: &str =
    "(external_where IS NULL AND NOT (COALESCE(origin, '') IN ('cli','claude-bg') AND adopted_at IS NULL))";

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
/// not Fleet's to use: Fleet is not told about it, and a dispatch that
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
/// (`ENHANCE_UNAVAILABLE` in `src/lib/cli-sessions.ts`).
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
    let folders: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT project_path FROM sessions \
         WHERE {TERMINAL_LINKED_SQL} AND project_path != ''"
    ))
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
    let held: Option<Option<String>> = sqlx::query_scalar(&format!(
        "UPDATE sessions SET claude_session_id = CASE \
         WHEN {TERMINAL_LINKED_SQL} AND claude_session_id IS NOT NULL THEN claude_session_id \
         ELSE ? END \
         WHERE id = ? RETURNING claude_session_id"
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> SqlitePool {
        crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db")
    }

    /// A row with only the NOT NULL columns of `sessions` that have no default.
    async fn insert_session(pool: &SqlitePool, id: &str, origin: Option<&str>) {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,origin) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',?)",
        )
        .bind(id)
        .bind(id)
        .bind(origin)
        .execute(pool)
        .await
        .expect("insert session row");
    }

    async fn insert_message(
        pool: &SqlitePool,
        id: &str,
        session_id: &str,
        upstream_uuid: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,timestamp,upstream_uuid) \
             VALUES (?,?,'user','[]','2026-01-01T00:00:00Z',?)",
        )
        .bind(id)
        .bind(session_id)
        .bind(upstream_uuid)
        .execute(pool)
        .await
        .map(|_| ())
    }

    #[tokio::test]
    async fn terminal_linked_rule_matches_sql_and_rust() {
        let pool = pool().await;
        insert_session(&pool, "a", Some("cli")).await;
        insert_session(&pool, "b", Some("claude-bg")).await;
        insert_session(&pool, "c", None).await;
        insert_session(&pool, "d", None).await;
        sqlx::query("UPDATE sessions SET external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'c'")
            .execute(&pool)
            .await
            .expect("mark c as seen open elsewhere");

        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {TERMINAL_LINKED_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["a", "b", "c"]);
        // The other way round, a row of Fleetify's own with a NULL origin
        // included.
        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {NOT_TERMINAL_LINKED_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["d"]);

        let rows = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let linked: Vec<bool> = rows.iter().map(is_terminal_linked).collect();
        assert_eq!(linked, vec![true, true, true, false]);
    }

    #[tokio::test]
    async fn only_a_surfaced_row_nobody_sent_to_is_unadopted() {
        let pool = pool().await;
        insert_session(&pool, "a", Some("cli")).await;
        insert_session(&pool, "b", Some("claude-bg")).await;
        insert_session(&pool, "c", Some("cli")).await;
        insert_session(&pool, "d", None).await;
        insert_session(&pool, "e", None).await;
        for set in [
            "adopted_at = '2026-11-27T00:00:00Z' WHERE id = 'c'",
            // One of Fleetify's own that was open in a terminal.
            "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'e'",
        ] {
            sqlx::query(&format!("UPDATE sessions SET {set}"))
                .execute(&pool)
                .await
                .expect("update row");
        }

        let rows = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let unadopted: Vec<bool> = rows.iter().map(is_unadopted).collect();
        assert_eq!(unadopted, vec![true, true, false, false, false]);

        // The same rule in SQL, as a filter and as a value. It is never
        // NULL, also not for a row whose origin is.
        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {UNADOPTED_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["a", "b"]);
        let values: Vec<Option<i64>> =
            sqlx::query_scalar(&format!("SELECT {UNADOPTED_SQL} FROM sessions ORDER BY id"))
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(values, [1, 1, 0, 0, 0].map(Some));
    }

    #[tokio::test]
    async fn untouched_rule_excludes_adopted_viewed_and_pinned_rows() {
        let pool = pool().await;
        for id in ["a", "b", "c", "d"] {
            insert_session(&pool, id, Some("cli")).await;
        }
        for set in [
            "adopted_at = '2026-11-27T00:00:00Z' WHERE id = 'b'",
            "viewed_at = '2026-11-27T00:00:00Z' WHERE id = 'c'",
            "pinned = 1 WHERE id = 'd'",
        ] {
            sqlx::query(&format!("UPDATE sessions SET {set}"))
                .execute(&pool)
                .await
                .expect("touch row");
        }

        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {UNTOUCHED_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["a"]);
    }

    #[tokio::test]
    async fn roster_leaves_out_rows_open_elsewhere_and_surfaced_rows_nobody_sent_to() {
        let pool = pool().await;
        // In: one of Fleetify's own, one of its own that was open in a
        // terminal and is closed again, and a surfaced row the user sent to.
        insert_session(&pool, "in-own", None).await;
        insert_session(&pool, "in-own-closed", None).await;
        insert_session(&pool, "in-adopted", Some("cli")).await;
        // Out: whatever is open elsewhere now, and a surfaced row nobody
        // sent to, of either origin.
        insert_session(&pool, "out-own-open", None).await;
        insert_session(&pool, "out-adopted-open", Some("cli")).await;
        insert_session(&pool, "out-cli", Some("cli")).await;
        insert_session(&pool, "out-bg", Some("claude-bg")).await;
        for set in [
            "adopted_at = '2026-11-27T00:00:00Z' WHERE id IN ('in-adopted', 'out-adopted-open')",
            "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'in-own-closed'",
            "external_where = 'terminal' WHERE id = 'out-own-open'",
            "external_where = 'background' WHERE id = 'out-adopted-open'",
        ] {
            sqlx::query(&format!("UPDATE sessions SET {set}"))
                .execute(&pool)
                .await
                .expect("update row");
        }

        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {ROSTER_ELIGIBLE_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["in-adopted", "in-own", "in-own-closed"]);
    }

    /// R45: opening a session makes a git repo of a folder that is none,
    /// for a folder the user picked in Fleetify. The folder of a
    /// terminal-linked row is told apart by this.
    #[tokio::test]
    async fn the_folder_of_a_terminal_linked_row_is_told_apart() {
        let pool = pool().await;
        for (id, origin, folder) in [
            ("surfaced", Some("cli"), "/home/u/notes"),
            ("background", Some("claude-bg"), "/home/u/bg/"),
            ("seen-open", None, "/home/u/seen"),
            ("archived", Some("cli"), "/home/u/archived"),
            ("own", None, "/home/u/own"),
            // Fleet's own row has no folder. Linked or not, that is not
            // "every folder".
            ("no-folder", Some("cli"), ""),
        ] {
            insert_session(&pool, id, origin).await;
            sqlx::query("UPDATE sessions SET project_path = ? WHERE id = ?")
                .bind(folder)
                .bind(id)
                .execute(&pool)
                .await
                .expect("set the folder");
        }
        for set in [
            "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'seen-open'",
            "archived_at = '2026-11-28T00:00:00Z', archived_by = 'auto' WHERE id = 'archived'",
        ] {
            sqlx::query(&format!("UPDATE sessions SET {set}"))
                .execute(&pool)
                .await
                .expect("update row");
        }

        for (folder, linked) in [
            ("/home/u/notes", true),
            // However either side spells the end of the path.
            ("/home/u/notes/", true),
            ("/home/u/bg", true),
            ("/home/u/seen", true),
            ("/home/u/archived", true),
            // A folder only Fleetify's own sessions use, and one no row has.
            ("/home/u/own", false),
            ("/home/u/elsewhere", false),
            // Not a folder inside one, nor the one it is in.
            ("/home/u/notes/drafts", false),
            ("/home/u", false),
            ("", false),
        ] {
            assert_eq!(
                linked_folder_in(&pool, folder).await.expect("ask the rows"),
                linked,
                "{folder:?}"
            );
        }
    }

    /// R56: the lock is about the folder, however the shell and the CLI
    /// spell it. A linked row keeps the folder exactly as the CLI reported
    /// it, and the shell asks with the folder the renderer has. Separators
    /// may differ, and so may case on Windows and macOS, whose file systems
    /// ignore it. On Linux, case makes another folder.
    #[tokio::test]
    async fn two_spellings_of_a_linked_folder_are_one_folder() {
        let pool = pool().await;
        let case_blind = cfg!(any(windows, target_os = "macos"));
        for (id, folder) in [
            ("forward", "C:/work/app"),
            ("back", r"D:\work\site\"),
            ("cased", "/home/u/Notes"),
        ] {
            insert_session(&pool, id, Some("cli")).await;
            row(&pool, id, &format!("project_path = '{folder}'")).await;
        }

        for (asked, linked) in [
            (r"C:\work\app", true),
            (r"C:\work\app\", true),
            ("C:/work/app/", true),
            (r"c:\work\app", case_blind),
            ("D:/work/site", true),
            (r"d:\work\site", case_blind),
            ("/home/u/Notes/", true),
            ("/home/u/notes", case_blind),
            ("C:/work/app2", false),
        ] {
            assert_eq!(
                linked_folder_in(&pool, asked).await.expect("ask the rows"),
                linked,
                "{asked:?}"
            );
        }
    }

    /// A folder reached through a link is the folder it leads to: what the
    /// CLI reports is where it runs, and the renderer may hold the link.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_linked_folder_reached_through_a_link_is_one_folder() {
        let pool = pool().await;
        let dir = tempfile::tempdir().expect("a temp dir");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("the folder");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("a link to it");
        let (real, link) = (
            real.to_str().expect("a UTF-8 path"),
            link.to_str().expect("a UTF-8 path"),
        );

        for (stored, asked) in [(real, link), (link, real)] {
            sqlx::query("DELETE FROM sessions")
                .execute(&pool)
                .await
                .expect("start over");
            insert_session(&pool, "surfaced", Some("cli")).await;
            sqlx::query("UPDATE sessions SET project_path = ? WHERE id = 'surfaced'")
                .bind(stored)
                .execute(&pool)
                .await
                .expect("set the folder");

            assert!(
                linked_folder_in(&pool, asked).await.expect("ask the rows"),
                "stored as {stored:?}, asked as {asked:?}"
            );
        }
    }

    #[tokio::test]
    async fn upstream_uuid_is_unique_per_session_only() {
        let pool = pool().await;
        insert_session(&pool, "s1", None).await;
        insert_session(&pool, "s2", None).await;

        insert_message(&pool, "m1", "s1", Some("u1"))
            .await
            .expect("first u1 in s1");
        match insert_message(&pool, "m2", "s1", Some("u1")).await {
            Err(sqlx::Error::Database(db)) => assert!(db.is_unique_violation(), "{db}"),
            other => panic!("second u1 in s1 must hit the unique index, got {other:?}"),
        }

        insert_message(&pool, "m3", "s2", Some("u1"))
            .await
            .expect("the same upstream_uuid in another session");
        insert_message(&pool, "m4", "s1", None)
            .await
            .expect("first NULL upstream_uuid in s1");
        insert_message(&pool, "m5", "s1", None)
            .await
            .expect("second NULL upstream_uuid in s1");
    }

    /// The row `id`, after `set` is applied to it.
    async fn row(pool: &SqlitePool, id: &str, set: &str) -> Session {
        sqlx::query(&format!("UPDATE sessions SET {set} WHERE id = ?"))
            .bind(id)
            .execute(pool)
            .await
            .expect("update row");
        sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("the row exists")
    }

    /// `id`'s status and upstream id.
    async fn status_and_upstream(pool: &SqlitePool, id: &str) -> (String, Option<String>) {
        sqlx::query_as("SELECT status, claude_session_id FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("the row exists")
    }

    /// One row of each kind, each on the conversation `conv`: `surfaced`
    /// (the poller made it), `seen` (one of Fleetify's own that was open in a
    /// terminal once) and `plain`.
    async fn one_row_of_each_kind(pool: &SqlitePool) -> [Session; 3] {
        insert_session(pool, "surfaced", Some("cli")).await;
        insert_session(pool, "seen", None).await;
        insert_session(pool, "plain", None).await;
        [
            row(pool, "surfaced", "claude_session_id = 'conv'").await,
            row(
                pool,
                "seen",
                "claude_session_id = 'conv', external_seen_at = '2026-11-27T00:00:00Z'",
            )
            .await,
            row(pool, "plain", "claude_session_id = 'conv'").await,
        ]
    }

    #[tokio::test]
    async fn linked_rows_refuse_provider_switch_and_keep_their_id() {
        let pool = pool().await;
        let [surfaced, seen, plain] = one_row_of_each_kind(&pool).await;

        for linked in [&surfaced, &seen] {
            let id = &linked.id;
            // Another provider, with or without an upstream id next to it.
            for upstream in [None, Some(None), Some(Some("conv")), Some(Some("other"))] {
                assert_eq!(
                    linked_row_patch(linked, Some("codex-cli"), upstream, None, None),
                    LinkedPatch::Refuse,
                    "{id}: to codex-cli with upstream {upstream:?}"
                );
            }
            // The row's own provider, or none: only the id is in question.
            for tool in [None, Some("claude-code")] {
                for upstream in [Some(None), Some(Some("other"))] {
                    assert_eq!(
                        linked_row_patch(linked, tool, upstream, None, None),
                        LinkedPatch::IgnoreUpstream,
                        "{id}: tool {tool:?} with upstream {upstream:?}"
                    );
                }
                for upstream in [None, Some(Some("conv"))] {
                    assert_eq!(
                        linked_row_patch(linked, tool, upstream, None, None),
                        LinkedPatch::Allow,
                        "{id}: tool {tool:?} with upstream {upstream:?}"
                    );
                }
            }
        }

        for tool in [None, Some("claude-code"), Some("codex-cli")] {
            for upstream in [None, Some(None), Some(Some("conv")), Some(Some("other"))] {
                assert_eq!(
                    linked_row_patch(&plain, tool, upstream, None, None),
                    LinkedPatch::Allow,
                    "plain: tool {tool:?} with upstream {upstream:?}"
                );
            }
        }
    }

    /// R34: Claude Code keeps a conversation under the folder and the account
    /// it was started in. A linked row that moved to another of either
    /// could not find its conversation again.
    #[tokio::test]
    async fn linked_rows_refuse_a_move_to_another_folder_or_account() {
        let pool = pool().await;
        one_row_of_each_kind(&pool).await;
        let at = "project_path = '/work/app', account_id = 'system'";
        let surfaced = row(&pool, "surfaced", at).await;
        let seen = row(&pool, "seen", at).await;
        let plain = row(&pool, "plain", at).await;

        for linked in [&surfaced, &seen] {
            let id = &linked.id;
            let patch = |folder, account| linked_row_patch(linked, None, None, folder, account);
            assert_eq!(
                patch(Some("/work/other"), None),
                LinkedPatch::Refuse,
                "{id}: to another folder"
            );
            assert_eq!(
                patch(None, Some("work")),
                LinkedPatch::Refuse,
                "{id}: to another account"
            );
            assert_eq!(
                patch(Some("/work/other"), Some("work")),
                LinkedPatch::Refuse,
                "{id}: to another folder and account"
            );
            // The values it has, patched again, move nothing.
            for (case, folder, account) in [
                ("its folder", Some("/work/app"), None),
                ("its account", None, Some("system")),
                ("both", Some("/work/app"), Some("system")),
            ] {
                assert_eq!(patch(folder, account), LinkedPatch::Allow, "{id}: {case}");
            }
            // A move is refused as a whole, whatever else the patch holds.
            assert_eq!(
                linked_row_patch(
                    linked,
                    Some("claude-code"),
                    Some(Some("other")),
                    Some("/work/other"),
                    Some("system"),
                ),
                LinkedPatch::Refuse,
                "{id}: to another folder, with another upstream id"
            );
            // Where it stays, only the id is in question, as before.
            assert_eq!(
                linked_row_patch(
                    linked,
                    None,
                    Some(Some("other")),
                    Some("/work/app"),
                    Some("system"),
                ),
                LinkedPatch::IgnoreUpstream,
                "{id}: in place, with another upstream id"
            );
        }

        // A row without an account follows the user's main account. Pinning
        // it to one, System too, is a move.
        let follows = row(&pool, "surfaced", "account_id = NULL").await;
        assert_eq!(
            linked_row_patch(&follows, None, None, None, Some("system")),
            LinkedPatch::Refuse
        );

        for folder in [None, Some("/work/app"), Some("/work/other")] {
            for (n, account) in [None, Some("system"), Some("work")].into_iter().enumerate() {
                assert_eq!(
                    linked_row_patch(&plain, None, None, folder, account),
                    LinkedPatch::Allow,
                    "plain: folder {folder:?}, account case {n}"
                );
            }
        }
    }

    #[test]
    fn auto_compaction_skips_linked_rows() {
        assert!(should_auto_compact(Some(0.95), true, false, false));
        assert!(!should_auto_compact(Some(0.95), true, false, true));
        assert!(!should_auto_compact(Some(0.50), true, false, false));
        // What kept it from firing before still does.
        assert!(!should_auto_compact(Some(0.95), false, false, false));
        assert!(!should_auto_compact(Some(0.95), true, true, false));
        assert!(!should_auto_compact(None, true, false, false));
        // It fires from the threshold on, as the fill is measured (an `f32`).
        let at = |fill: f32| should_auto_compact(Some(f64::from(fill)), true, false, false);
        assert!(at(AUTO_COMPACT_THRESHOLD));
        assert!(!at(AUTO_COMPACT_THRESHOLD - 0.01));
    }

    #[tokio::test]
    async fn manual_compaction_is_refused_on_linked_rows_only() {
        let pool = pool().await;
        let [surfaced, seen, plain] = one_row_of_each_kind(&pool).await;

        for linked in [&surfaced, &seen] {
            assert_eq!(
                compaction_refusal(linked),
                Some("Claude Code compacts this session itself."),
                "{}",
                linked.id
            );
        }
        assert_eq!(compaction_refusal(&plain), None);
    }

    /// R32: the id a turn reports never re-points a terminal-linked row.
    #[tokio::test]
    async fn a_turns_upstream_id_never_repoints_a_linked_row() {
        let logs = crate::test_support::LogCapture::start();
        let pool = pool().await;
        one_row_of_each_kind(&pool).await;
        // A linked row that has no id yet: its first turn gives it one.
        insert_session(&pool, "new", Some("cli")).await;

        for id in ["surfaced", "seen", "plain", "new"] {
            store_turn_upstream(&pool, id, "other")
                .await
                .expect("the statement runs");
        }

        for (id, holds) in [
            ("surfaced", "conv"),
            ("seen", "conv"),
            ("plain", "other"),
            ("new", "other"),
        ] {
            let (_, upstream) = status_and_upstream(&pool, id).await;
            assert_eq!(upstream.as_deref(), Some(holds), "{id}");
        }

        // Once it has one, that is the one it keeps.
        store_turn_upstream(&pool, "new", "another")
            .await
            .expect("the statement runs");
        let (_, upstream) = status_and_upstream(&pool, "new").await;
        assert_eq!(upstream.as_deref(), Some("other"));

        // Each id that was not stored is in the log, and no other.
        let logged = logs.text();
        let not_stored: Vec<&str> = logged
            .lines()
            .filter(|line| line.contains("the id its turn reported is not stored"))
            .collect();
        assert_eq!(not_stored.len(), 3, "{logged}");
        for (line, session, reported) in [
            (not_stored[0], "surfaced", "other"),
            (not_stored[1], "seen", "other"),
            (not_stored[2], "new", "another"),
        ] {
            assert!(line.contains("DEBUG"), "{line}");
            assert!(line.contains(&format!("session={session}")), "{line}");
            assert!(line.contains(&format!("reported={reported}")), "{line}");
        }
    }

    #[tokio::test]
    async fn startup_error_reset_keeps_linked_ids() {
        let pool = pool().await;
        one_row_of_each_kind(&pool).await;
        sqlx::query("UPDATE sessions SET status = 'error'")
            .execute(&pool)
            .await
            .expect("every row ended in an error");
        // A row that is fine is none of the reset's business.
        insert_session(&pool, "fine", None).await;
        row(
            &pool,
            "fine",
            "claude_session_id = 'conv', status = 'stopped'",
        )
        .await;

        crate::reset_errored_sessions(&pool)
            .await
            .expect("the reset runs");

        let idle = |upstream: Option<&str>| ("idle".to_string(), upstream.map(String::from));
        assert_eq!(
            status_and_upstream(&pool, "surfaced").await,
            idle(Some("conv"))
        );
        assert_eq!(status_and_upstream(&pool, "seen").await, idle(Some("conv")));
        assert_eq!(status_and_upstream(&pool, "plain").await, idle(None));
        assert_eq!(
            status_and_upstream(&pool, "fine").await,
            ("stopped".to_string(), Some("conv".to_string()))
        );
    }

    #[test]
    fn external_enums_use_the_stored_strings() {
        assert_eq!(ExternalWhere::Terminal.as_str(), "terminal");
        assert_eq!(ExternalWhere::Background.as_str(), "background");
        assert_eq!(ExternalState::Working.as_str(), "working");
        assert_eq!(ExternalState::Idle.as_str(), "idle");
        assert_eq!(ExternalState::NeedsYou.as_str(), "needs_you");
    }
}
