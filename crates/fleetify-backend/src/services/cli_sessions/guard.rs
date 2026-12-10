//! The guard: Fleetify never starts a turn on a session that is open
//! elsewhere.
//!
//! A CLI in a terminal and a turn of Fleetify's would both write the same
//! transcript. So right before a turn starts, whoever asked for it, the
//! adapter's listing is taken afresh ([`check`]), one for the checks that
//! want it at about the same time (`shared_listing`). A session that is
//! listed gets no turn. Neither does one that can't be checked while it is
//! tied to a terminal: unknown is never read as "closed".
//!
//! That is Claude Code's listing. A row of another provider that has an
//! adapter gets no turn while the poller, watching that provider, has its
//! session open elsewhere: as the row says right before the turn
//! ([`held_elsewhere`]).
//!
//! [`begin_turn`] and [`end_turn`] are what a flow that runs turns calls
//! around each one. They also keep the row and its mirror right: the row
//! counts as adopted from its first turn on, the mirror is brought up to
//! date before the turn, and its cursor moves past the turn afterwards.

use std::borrow::Cow;
use std::future::Future;
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::{
    claude, importer, is_terminal_linked, is_unadopted, poller, reconcile, settings,
    AccountListing, ExternalWhere, LiveSession,
};
use crate::models::session::Session;
use crate::services::exec_target::ExecTarget;
use crate::services::{accounts, claude_history};
use crate::session_manager::SessionManager;

/// The rows whose turns the guard covers, by `sessions.tool`: the ones a
/// turn of Claude Code's can run on.
///
/// - Claude Code ([`claude::TOOL`]) is the only provider whose listing the
///   guard takes afresh. Another provider's rows go by what the poller
///   last found ([`held_elsewhere`]).
/// - `auto` gets its provider picked turn by turn, after the guard has run.
///   When that is Claude Code, the turn continues what a Claude Code row's
///   would: the id the row keeps from an earlier Claude turn, or the newest
///   conversation in its folder. So such a row is judged as if every turn
///   of it were Claude's. The id it keeps may also be another provider's,
///   from a turn that was routed there. Claude Code can't resume that one
///   and continues in the row's folder instead: see [`id_is_orphaned`].
const GUARDED_TOOLS: [&str; 2] = [claude::TOOL, "auto"];

/// How long the fresh listing may take before the answer is "unknown".
///
/// The listing gets the time the poller gives it: each account's run of
/// `claude agents` has [`claude::LIST_TIMEOUT`], and one that takes longer
/// counts as unknown on its own, as in the poller. A listing usually takes
/// about 0.1 s. The second on top is for what comes before those runs (the
/// accounts are read first), so that the guard doesn't give up on the whole
/// listing a moment before a hung account's run does: the accounts that
/// answered still count. So a send waits about [`claude::LIST_TIMEOUT`]
/// while `claude agents` hangs, and at most this long, when what comes
/// before the runs stalls too.
///
/// It is a check's whole wait, the wait for a listing another check started
/// included ([`shared_listing`]). That listing started before the check
/// came, so it is over sooner than one of its own would be.
const CHECK_TIMEOUT: Duration = claude::LIST_TIMEOUT.saturating_add(Duration::from_secs(1));

/// How long a listing that is over still answers the checks that come
/// after it ([`shared_listing`]).
const REUSE_FOR: Duration = Duration::from_millis(500);

/// The guard's latest listing ([`shared_listing`]).
static LATEST: tokio::sync::Mutex<Latest> = tokio::sync::Mutex::const_new(Latest {
    running: None,
    done: None,
});

/// A listing that is over: when it was, and what it found.
type Listed = (tokio::time::Instant, Vec<AccountListing>);

/// What [`shared_listing`] keeps of the guard's listings.
struct Latest {
    /// The task that runs a listing, until a check has taken its answer.
    /// A check holds the lock while it waits for it, so another check finds
    /// it here only when the one that waited was given up on (its timeout,
    /// or its sender gone). It may be over by then.
    running: Option<tokio::task::JoinHandle<Listed>>,
    /// The last listing whose answer a check took.
    done: Option<Listed>,
}

impl Latest {
    /// Wait for the listing in [`Self::running`], if there is one, and keep
    /// its answer in [`Self::done`]. One that could not be finished found
    /// nothing, which says nothing about any row: unknown.
    async fn settle(&mut self) {
        let Some(running) = self.running.as_mut() else {
            return;
        };
        let listed = running.await.unwrap_or_else(|e| {
            tracing::warn!("the listing for a check before a turn could not be finished: {e}");
            (tokio::time::Instant::now(), Vec::new())
        });
        self.running = None;
        self.done = Some(listed);
    }

    /// What the last listing found, for a check that came at `arrived`:
    /// when that listing was over after it came, or less than
    /// [`REUSE_FOR`] before.
    fn answer_for(&self, arrived: tokio::time::Instant) -> Option<Vec<AccountListing>> {
        let (finished, listings) = self.done.as_ref()?;
        (arrived.saturating_duration_since(*finished) < REUSE_FOR).then(|| listings.clone())
    }
}

/// What is open under every Claude account, for a check before a turn: one
/// listing for the checks that want one at about the same time. A Fleet
/// broadcast checks a row for each of its targets at once, and each check
/// would otherwise start a `claude` per account.
///
/// - A check that comes while a listing runs waits for it and takes its
///   answer.
/// - So does a check that comes less than [`REUSE_FOR`] after a listing was
///   over.
/// - Any other check starts a listing, without waiting for one first.
///
/// So no check waits for one listing and then starts another of its own.
/// The listing runs in a task of its own, and goes on when the check that
/// started it is given up on: the next check takes its answer, if it is
/// not over too long before that check came. Each listing takes its own
/// `since` ([`claude::list_live`]), so what it leaves out as Fleetify's own
/// processes is what was registered while it ran.
pub(crate) async fn shared_listing(pool: &SqlitePool) -> Vec<AccountListing> {
    let pool = pool.clone();
    shared_listing_in(
        &LATEST,
        move || async move { claude::list_live(&pool).await },
    )
    .await
}

/// [`shared_listing`] over the listings `latest` keeps, where `list` starts
/// a listing. The guard's own are in [`LATEST`], and `list` is
/// [`claude::list_live`]; a test brings a listing of its own, which needs no
/// `claude`, and the latest listing that goes with it.
async fn shared_listing_in<L, F>(
    latest: &tokio::sync::Mutex<Latest>,
    list: L,
) -> Vec<AccountListing>
where
    L: FnOnce() -> F,
    F: Future<Output = Vec<AccountListing>> + Send + 'static,
{
    let arrived = tokio::time::Instant::now();
    let mut latest = latest.lock().await;
    latest.settle().await;
    if let Some(listings) = latest.answer_for(arrived) {
        return listings;
    }
    let listing = list();
    latest.running = Some(tokio::spawn(async move {
        let listings = listing.await;
        (tokio::time::Instant::now(), listings)
    }));
    latest.settle().await;
    // Over after this check came, so it is the answer.
    latest.answer_for(arrived).unwrap_or_default()
}

/// How a session stands outside Fleetify: what a refusal carries, and what
/// `GET /sessions/{id}/external` answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExternalInfo {
    /// `Some(true)`: open elsewhere. `None`: that could not be checked.
    /// `Some(false)`: not open, which is never part of a refusal.
    pub open: Option<bool>,
    /// Who holds it: `terminal` or `background`.
    #[serde(rename = "where")]
    pub where_: Option<String>,
    /// What it is doing there: `working`, `idle` or `needs_you`.
    pub state: Option<String>,
    /// How Fleetify could make the holder let go: `auto` (it can close the
    /// session itself), `guided` (the user has to) or `none`.
    pub release: String,
    /// Whether the conversation can be continued in a copy instead.
    pub can_copy: bool,
}

/// What the guard says about a turn on a row.
#[must_use = "a refused turn must not start"]
#[derive(Debug, Clone, PartialEq)]
pub enum GuardOutcome {
    /// The turn may start.
    Clear,
    /// The turn must not start.
    Refuse(ExternalInfo),
}

impl GuardOutcome {
    /// The outcome as `GET /sessions/{id}/external` answers it: a refusal's
    /// own data, or "not open" for a row whose turn may start.
    pub fn into_info(self) -> ExternalInfo {
        match self {
            Self::Refuse(info) => info,
            Self::Clear => ExternalInfo {
                open: Some(false),
                where_: None,
                state: None,
                release: "none".to_string(),
                can_copy: false,
            },
        }
    }
}

/// [`judge`] for a row whose id is taken at its word: as one Claude Code can
/// resume. A row no turn of Claude Code's can run on, or one whose turn
/// would continue no upstream conversation, is always clear.
///
/// Whether the id can be resumed is a question for the disk, which
/// [`check`] asks first (`id_is_orphaned`). So only the tests judge a row
/// this way: every sender goes through [`check`] or [`begin_turn`].
#[cfg(test)]
fn decide(s: &Session, fresh: Option<&[LiveSession]>) -> GuardOutcome {
    match continues(s, false) {
        Some(continues) => judge(s, continues, fresh),
        None => GuardOutcome::Clear,
    }
}

/// Whether a turn may start on `s`, whose turn would continue `continues`,
/// given what a fresh listing says is open: one entry per conversation.
/// `fresh` is `None` when the listing that speaks for the row is unknown.
///
/// - With a listing, a row that continues a conversation by its id is
///   refused exactly when that conversation is in it.
/// - With a listing, a row whose first turn would continue the newest
///   conversation in its folder is refused while any session is open in
///   that folder. Which conversation the CLI would pick is not known here,
///   and it may be that one.
/// - Without a listing, a row is refused when it is tied to a terminal or
///   was last seen open. Any other row is clear: nothing ever said it was
///   open anywhere but in Fleetify.
fn judge(s: &Session, continues: Continues<'_>, fresh: Option<&[LiveSession]>) -> GuardOutcome {
    let Some(live) = fresh else {
        if !is_terminal_linked(s) && s.external_where.is_none() {
            return GuardOutcome::Clear;
        }
        return refused_as_unknown(s);
    };
    match continues {
        Continues::Conversation(upstream) => {
            let Some(entry) = live.iter().find(|entry| entry.upstream_id == upstream) else {
                return GuardOutcome::Clear;
            };
            // Fleetify can end a background session itself. One in a
            // terminal it can only end where it can signal the terminal's
            // CLI, and a holder of a kind it has no name for not at all.
            let release = match entry.where_ {
                _ if !entry.known_kind => "guided",
                ExternalWhere::Background => "auto",
                ExternalWhere::Terminal if cfg!(unix) => "auto",
                ExternalWhere::Terminal => "guided",
            };
            listed_open(entry, release, true)
        }
        Continues::NewestIn(folder) => {
            let Some(entry) = live.iter().find(|entry| same_project(&entry.cwd, folder)) else {
                return GuardOutcome::Clear;
            };
            // That session is not the row's: the row is tied to no
            // conversation the CLI can resume, so there is none for
            // Fleetify to take over or to copy.
            listed_open(entry, "none", false)
        }
    }
}

/// The refusal of a turn on `s` that may or may not start: it couldn't be
/// checked. It carries where the row was last seen, which is not known to
/// hold now.
fn refused_as_unknown(s: &Session) -> GuardOutcome {
    GuardOutcome::Refuse(ExternalInfo {
        open: None,
        where_: s.external_where.clone(),
        state: s.external_state.clone(),
        release: "none".to_string(),
        can_copy: false,
    })
}

/// The refusal for a session that the listing has as open.
fn listed_open(entry: &LiveSession, release: &str, can_copy: bool) -> GuardOutcome {
    GuardOutcome::Refuse(ExternalInfo {
        open: Some(true),
        where_: Some(entry.where_.as_str().to_string()),
        state: Some(entry.state.as_str().to_string()),
        release: release.to_string(),
        can_copy,
    })
}

/// What a turn on a row would continue upstream.
enum Continues<'a> {
    /// The conversation with this id: the CLI is started with `--resume`.
    Conversation(&'a str),
    /// The newest conversation in this folder, whichever that is: the CLI is
    /// started with `--continue`. That is the first turn of a row made to
    /// continue one, which has no id yet, and every turn of a row whose id
    /// the bridge gives up on ([`id_is_orphaned`]).
    NewestIn(&'a str),
}

/// What a turn on `s` would continue, if the guard covers it
/// ([`GUARDED_TOOLS`]). `None` for another provider's row, and for a row
/// whose turn starts a conversation of its own. `id_is_orphaned` says that
/// the bridge would give up on the id the row holds and continue in the
/// row's folder ([`id_is_orphaned`]).
///
/// This follows how the Claude bridge builds its command line
/// (`ClaudeBridge::build_command`), and what it does about an id without a
/// transcript (`ClaudeBridge::send_message`). A row whose compaction waits
/// to reseed its next turn, and that has no id, starts a conversation of
/// its own on that turn, whatever mode it was made in: every sender runs it
/// as a new one (`engine::turn_mode`). A turn that ended after the
/// compaction may have stored an id since, and such a row is judged by that
/// id, as the bridge resumes it.
///
/// A row that runs on a server continues nothing here: its conversation
/// lives on the server, where no local listing reaches.
fn continues(s: &Session, id_is_orphaned: bool) -> Option<Continues<'_>> {
    if !GUARDED_TOOLS.contains(&s.tool.as_str())
        || matches!(s.exec_target(), ExecTarget::Ssh { .. })
    {
        return None;
    }
    let newest_in_folder = match s.claude_session_id.as_deref() {
        Some(upstream) if !id_is_orphaned => return Some(Continues::Conversation(upstream)),
        // `--resume` of this id would fail, so the bridge runs `--continue`.
        Some(_) => true,
        None => {
            matches!(s.session_mode.as_str(), "continue" | "resume") && !s.compact_reseed_pending
        }
    };
    let folder = turn_folder(s);
    (newest_in_folder && !folder.is_empty()).then_some(Continues::NewestIn(folder))
}

/// The folder a turn on `s` runs in: the row's worktree when it has one,
/// else its project folder.
fn turn_folder(s: &Session) -> &str {
    s.worktree_path
        .as_deref()
        .filter(|path| !path.is_empty())
        .unwrap_or(&s.project_path)
}

/// Whether the Claude bridge would give up on the id `s` holds and continue
/// in the row's folder instead.
///
/// Before a turn, the bridge looks for the transcript of the id it is to
/// resume. When there is none, `claude --resume <id>` would fail, so it runs
/// `claude --continue`: the newest conversation in the folder, whichever
/// that is, and it may be one that is open in a terminal. An id has no
/// transcript when the transcript is gone, when the row's folder changed,
/// and whenever the id is another provider's: every provider's id is stored
/// in `claude_session_id`, and an Auto row keeps the one of its last turn.
///
/// This asks what the bridge asks (`ClaudeBridge::send_message`), with the
/// helper it uses:
///
/// - A row that runs in a container: no. The transcript is the container's,
///   and the bridge leaves the id to the CLI in there.
/// - A terminal-linked row: no. The bridge keeps such a row on its
///   conversation (`ClaudeBridge::keep_upstream`): without a transcript the
///   turn fails with the reason, and continues nothing. So the row is judged
///   by its id. A refusal over whatever else is open in its folder would
///   name the wrong cause, and the turn's own error names the right one.
/// - A row under an account with a config dir of its own: no. Without a
///   transcript there the bridge starts a new conversation, which continues
///   nothing.
/// - Any other row: yes, when no transcript of the id is found for the
///   folder the turn runs in, under the System account's config dir
///   (`$CLAUDE_CONFIG_DIR` when it is set, else `~/.claude`): a turn with
///   no account of its own runs `claude` with Fleetify's environment.
async fn id_is_orphaned(pool: &SqlitePool, s: &Session) -> bool {
    let Some(upstream) = s.claude_session_id.as_deref() else {
        return false;
    };
    if !GUARDED_TOOLS.contains(&s.tool.as_str())
        || !matches!(s.exec_target(), ExecTarget::Local)
        || is_terminal_linked(s)
    {
        return false;
    }
    let env = accounts::resolve_env(
        pool,
        claude::TOOL,
        s.account_id.as_deref(),
        s.user_id.as_deref().unwrap_or(""),
    )
    .await;
    if env
        .iter()
        .any(|(key, _)| key == accounts::CLAUDE_CONFIG_DIR)
    {
        return false;
    }
    // Finding none means reading the index of every project folder.
    let (folder, upstream) = (turn_folder(s).to_string(), upstream.to_string());
    let found = tokio::task::spawn_blocking(move || {
        claude_history::resume_conversation_exists(&folder, &upstream)
    })
    .await;
    match found {
        Ok(exists) => !exists,
        Err(e) => {
            tracing::warn!(session = %s.id, "could not look for the transcript of the row's id: {e}");
            false
        }
    }
}

/// Whether `claude --continue` in `folder` would look where a session
/// started in `cwd` is filed. A session whose listing gave no folder is
/// filed nowhere.
///
/// Claude Code files a conversation under a project folder it names after
/// the folder the CLI runs in: every character that isn't an ASCII letter
/// or digit becomes `-` ([`claude_history::encode_project_dir`]). So
/// `C:\work\app` and `C:/work/app` are filed together, however each spells
/// its end, and so are `/work/my-app` and `/work/my_app`. On Windows and
/// macOS, whose file systems ignore case by default, so are two names that
/// differ only in case.
fn same_project(cwd: &str, folder: &str) -> bool {
    const ENDS: [char; 2] = ['/', '\\'];
    if cwd.is_empty() {
        return false;
    }
    let filed_as = |path: &str| claude_history::encode_project_dir(path.trim_end_matches(ENDS));
    let (cwd, folder) = (filed_as(cwd), filed_as(folder));
    if cfg!(any(windows, target_os = "macos")) {
        cwd.eq_ignore_ascii_case(&folder)
    } else {
        cwd == folder
    }
}

/// What a round of listings says is open, for a row of `account_id`. `None`
/// when the listings that speak for the row are unknown. Which ones those
/// are is the rule a row is closed by ([`reconcile::listed_for_certain`]),
/// so that a row the poller would close is one the guard can clear:
///
/// - A row with an account is spoken for by that account's own listing,
///   which has to have succeeded.
/// - A row without one follows the user's main account, and which listing
///   that is isn't known here, so every listing has to have succeeded.
/// - So it is for a row whose account has no listing at all: an account
///   the user removed, a `~/.claude-<name>` folder that is gone, an account
///   of another provider on a row set to Auto. Nothing speaks for it, and
///   read as unknown it would be refused for good.
///
/// Otherwise it is what the listings that succeeded hold, whatever their
/// account: a conversation is matched by its id alone. A conversation that
/// is listed more than once (by a terminal and by the background supervisor,
/// say) is one entry, merged the way its row shows it
/// ([`reconcile::collapse`]).
fn fresh_for(listings: &[AccountListing], account_id: Option<&str>) -> Option<Vec<LiveSession>> {
    reconcile::listed_for_certain(listings, account_id).then(|| reconcile::collapse(listings))
}

/// Whether a turn may start on `s` right now, from a fresh listing of what
/// is open under every Claude account, which the checks at about the same
/// time share (`shared_listing`). The listing gets `CHECK_TIMEOUT`;
/// past that, what is open is unknown. A row of another provider goes by
/// what the poller found, as the row stands now ([`as_it_stands`]).
pub async fn check(pool: &SqlitePool, s: &Session) -> GuardOutcome {
    let id_is_orphaned = id_is_orphaned(pool, s).await;
    let s = as_it_stands(pool, s).await;
    check_with(&s, id_is_orphaned, shared_listing(pool)).await
}

/// [`check`] for a row whose id is or isn't one Claude Code can resume,
/// over the listings `listings` resolves to. They are never asked for (the
/// future is dropped unpolled, so no CLI is started) when the row is one
/// Claude Code's listing has nothing to say about: such a row goes by
/// [`held_elsewhere`].
async fn check_with<L>(s: &Session, id_is_orphaned: bool, listings: L) -> GuardOutcome
where
    L: Future<Output = Vec<AccountListing>>,
{
    let Some(continues) = continues(s, id_is_orphaned) else {
        return held_elsewhere(s);
    };
    let fresh = match tokio::time::timeout(CHECK_TIMEOUT, listings).await {
        Ok(listings) => fresh_for(&listings, s.account_id.as_deref()),
        Err(_) => {
            tracing::debug!(
                session = %s.id,
                "the listing took too long: whether the session is open elsewhere is unknown"
            );
            None
        }
    };
    judge(s, continues, fresh.as_deref())
}

/// Whether a turn may start on a row that Claude Code's listing has nothing
/// to say about ([`continues`]), going by what the poller last found.
///
/// A row of another provider that has an adapter ([`watched`]) is refused
/// while its session is open elsewhere: the row is marked so
/// (`external_where`) from the pass that found it open to the pass that
/// finds it gone, a few seconds apart. Those adapters read the provider's
/// own files and sockets, not a CLI, and the guard takes no listing of its
/// own for them: it reads the marker afresh instead, and goes by it only
/// while the poller watches the provider ([`as_it_stands`]). Fleetify can't
/// make what holds such a session let go: the user closes it there.
///
/// Any other row is clear: nothing Fleetify watches says it is open.
fn held_elsewhere(s: &Session) -> GuardOutcome {
    match s.external_where.as_deref() {
        Some(where_) if watched(s) => GuardOutcome::Refuse(ExternalInfo {
            open: Some(true),
            where_: Some(where_.to_string()),
            state: s.external_state.clone(),
            release: "guided".to_string(),
            can_copy: false,
        }),
        _ => GuardOutcome::Clear,
    }
}

/// Whether `s` is a row of another provider than Claude Code that has an
/// adapter ([`super::ADAPTERS`]), whose turns go by what the poller found
/// ([`held_elsewhere`]).
fn watched(s: &Session) -> bool {
    s.tool != claude::TOOL && super::adapter(&s.tool).is_some()
}

/// `s` as the guard is to judge it right before a turn. A row of another
/// provider that has an adapter ([`watched`]) gets the marker that says it
/// is open elsewhere as the database holds it now. Any other row is judged
/// as it came: Claude Code's listing is taken afresh for it.
///
/// - The copy a sender holds was read before it waited for the turn to
///   start (a turn's driver reads its row, then waits for a registry), and
///   a pass of the poller may have marked the session open since, or found
///   it gone. A marker that can't be read leaves the copy's.
/// - The marker counts only while the poller watches the provider: the
///   main switch and the provider's own are on ([`watching`]). With either
///   turned off, the poller's next pass closes the provider's rows, which
///   may come late behind a slow pass, and until then nothing that watches
///   the session says it is open.
async fn as_it_stands<'s>(pool: &SqlitePool, s: &'s Session) -> Cow<'s, Session> {
    if !watched(s) {
        return Cow::Borrowed(s);
    }
    let mut current = s.clone();
    if !watching(pool, &s.tool).await {
        current.external_where = None;
        current.external_state = None;
        return Cow::Owned(current);
    }
    let marker: sqlx::Result<Option<(Option<String>, Option<String>)>> =
        sqlx::query_as("SELECT external_where, external_state FROM sessions WHERE id = ?")
            .bind(&s.id)
            .fetch_optional(pool)
            .await;
    match marker {
        Ok(Some((where_, state))) => {
            current.external_where = where_;
            current.external_state = state;
        }
        // The row is gone: what that does to the turn isn't the guard's to
        // say.
        Ok(None) => {}
        Err(e) => tracing::warn!(
            session = %s.id,
            "could not read whether a session is open elsewhere now, \
             so it goes by the row as it was read: {e}"
        ),
    }
    Cow::Owned(current)
}

/// Whether the poller watches provider `tool` now: "Sessions in other apps"
/// and the provider's own switch are both on. A switch that can't be read
/// counts as on, as for the poller, which changes no row on a main switch it
/// can't read, and lists a provider whose switch it can't read.
async fn watching(pool: &SqlitePool, tool: &str) -> bool {
    match poller::read_enabled(pool).await {
        Ok(false) => return false,
        Ok(true) => {}
        Err(e) => tracing::warn!(
            "could not read the terminal sessions switch, so the rows open \
             elsewhere count as watched: {e}"
        ),
    }
    settings::provider_enabled(pool, tool)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(
                provider = tool,
                "could not read a provider's switch, so its rows open elsewhere \
                 count as watched: {e}"
            );
            true
        })
}

/// The user sent to a row from Fleetify, so a row the poller surfaced now
/// counts as brought into Fleetify. Only the first time is recorded, and
/// only a surfaced row is marked.
///
/// From then on telemetry hears of the row like of any other session, so
/// the adoption sends its session start, once: only the send that marks the
/// row does. It is named by its folder (`reported_title`).
pub async fn mark_adopted(
    pool: &SqlitePool,
    sm: &SessionManager,
    s: &Session,
) -> anyhow::Result<()> {
    // Most turns run on a row that has nothing to mark. Neither answer can
    // be out of date: where a row came from never changes, and its
    // adoption is never taken back.
    if !is_unadopted(s) {
        return Ok(());
    }
    let now = Utc::now();
    let done = sqlx::query(
        "UPDATE sessions SET adopted_at = ? \
         WHERE id = ? AND origin IN ('cli','claude-bg') AND adopted_at IS NULL",
    )
    .bind(now.to_rfc3339())
    .bind(&s.id)
    .execute(pool)
    .await?;
    if done.rows_affected() > 0 {
        sm.report_session_start(s, reported_title(s), now);
    }
    Ok(())
}

/// The title an adopted terminal session is reported under: the name of
/// its folder, which is what a session made in Fleetify is titled after
/// unless the user named it.
///
/// The row's own title is not sent. It comes from the user's conversation
/// in the terminal: the title Claude Code gave it, or the start of its
/// first prompt. Dashboard sync sends no prompt beyond a title the user
/// set or Fleetify made from a folder (`docs/ANALYTICS.md`).
fn reported_title(s: &Session) -> Option<&str> {
    s.project_path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|folder| !folder.is_empty())
}

/// Why a turn was refused, for a sender that relays it in words: Fleet
/// dispatch, an @mention, a plan or delegate batch, the dispatch tool.
///
/// It says what is true of the session `title`, going by the refusal:
///
/// - That it couldn't be checked, when what is open is unknown. The row may
///   have been open when it was last seen, which is not known to hold now.
/// - That it runs in the background, when the background supervisor holds
///   it. No terminal has it then, and it is ended another way.
/// - Otherwise that it is open in a terminal.
pub fn refusal_reason(title: &str, info: &ExternalInfo) -> String {
    if info.open.is_none() {
        return format!("Couldn't check whether {title} is open in a terminal");
    }
    if info.where_.as_deref() == Some(ExternalWhere::Background.as_str()) {
        return format!("{title} is running in the background");
    }
    format!("{title} is open in a terminal")
}

/// The event a refused send gets on its socket.
pub fn refusal_event(session_id: &str, info: &ExternalInfo) -> Value {
    json!({
        "type": "external_open",
        "session_id": session_id,
        "open": info.open,
        "where": info.where_,
        "state": info.state,
        "release": info.release,
        "can_copy": info.can_copy,
    })
}

/// What comes before a turn Fleetify runs on `s`, whoever asked for it.
///
/// On [`GuardOutcome::Refuse`] the turn must not start, and the row isn't
/// adopted. Otherwise:
///
/// - Its mirror is up to date. [`end_turn`] moves the cursor past
///   everything the transcript holds by then, so what a terminal wrote and
///   wasn't imported yet would otherwise be skipped for good. While another
///   turn of Fleetify's runs on the row, the mirror is left as it is: what
///   the transcript gained since is that turn's. The two turns aren't held
///   one behind the other (R59), so the one that ends first sets the row's
///   status while the other still runs. Its `end_turn` moves the cursor
///   past both as far as they are, but the import tick reads the row again
///   from then on, and can mirror what the other turn writes after that.
/// - The row counts as adopted. This comes before the turn's first status
///   change: from there on the row is reported like any other session,
///   starting with its session start ([`mark_adopted`]).
///
/// A mirror that can't be brought up to date refuses the turn, as a
/// listing that failed does: whether it may start is unknown. That is a
/// row linked to a transcript. A row without one has no mirror, and a
/// catch-up that fails on it (the database can't be read, say) is only
/// logged.
pub async fn begin_turn(pool: &SqlitePool, sm: &SessionManager, s: &Session) -> GuardOutcome {
    begin_turn_over(pool, sm, s, shared_listing(pool)).await
}

/// [`begin_turn`] over the listings `listings` resolves to, which a sender
/// passes on: [`shared_listing`], or what its tests stand in for it. They
/// are never asked for when the row is one the guard has nothing to say
/// about.
pub(crate) async fn begin_turn_over<L>(
    pool: &SqlitePool,
    sm: &SessionManager,
    s: &Session,
    listings: L,
) -> GuardOutcome
where
    L: Future<Output = Vec<AccountListing>>,
{
    let id_is_orphaned = id_is_orphaned(pool, s).await;
    begin_turn_with(pool, sm, s, id_is_orphaned, listings).await
}

/// [`begin_turn`] over the listings `listings` resolves to.
async fn begin_turn_with<L>(
    pool: &SqlitePool,
    sm: &SessionManager,
    s: &Session,
    id_is_orphaned: bool,
    listings: L,
) -> GuardOutcome
where
    L: Future<Output = Vec<AccountListing>>,
{
    let current = as_it_stands(pool, s).await;
    let outcome = check_with(&current, id_is_orphaned, listings).await;
    if outcome != GuardOutcome::Clear {
        return outcome;
    }
    if let Err(e) = importer::import_session(pool, sm, &s.id).await {
        // Only a row linked to a transcript has a mirror the turn's end
        // would skip past. Any other row has nothing to catch up, and
        // whether its turn may start doesn't depend on it.
        if s.transcript_path.is_some() {
            tracing::warn!(
                session = %s.id,
                "could not bring the mirror up to date before a turn, so it doesn't start: {e:#}"
            );
            return refused_as_unknown(s);
        }
        tracing::warn!(
            session = %s.id,
            "could not look for a mirror to bring up to date before a turn: {e:#}"
        );
    }
    if let Err(e) = mark_adopted(pool, sm, s).await {
        tracing::warn!(session = %s.id, "could not mark the row as adopted: {e:#}");
    }
    outcome
}

/// Set the status a turn of Fleetify's ends with: `idle`, `error` or
/// `stopped`.
///
/// The mirror's cursor moves to the end of the transcript first. The import
/// tick leaves a row alone only while its status is `running`, and the
/// transcript holds this turn too, which Fleetify stored itself while it
/// streamed. With the status set first, a tick in between would import the
/// turn a second time.
pub async fn end_turn(pool: &SqlitePool, sm: &SessionManager, session_id: &str, status: &str) {
    if let Err(e) = importer::advance_to_end(pool, session_id).await {
        tracing::warn!(
            session = %session_id,
            "could not move the mirror past a turn of Fleetify's: {e:#}"
        );
    }
    if let Err(e) = sm.update_status(pool, session_id, status).await {
        tracing::warn!(session = %session_id, "could not set the status a turn ends with: {e:#}");
    }
}

#[cfg(test)]
mod tests;
