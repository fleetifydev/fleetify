//! The runs of Fleetify's own that a provider may list like sessions
//! someone has open, and which every adapter but Claude Code's leaves out
//! of its listing ([`leave_out`]).
//!
//! Fleetify runs the providers' CLIs itself, over their agent protocols.
//! Read as a session someone has open, such a run would get a row of its
//! own beside the row it runs for, or mark that row as open elsewhere. Three
//! things tell a run of Fleetify's:
//!
//! - Its process, where the listing names one: a pid Fleetify registered
//!   when it started it ([`spawned`]). Some CLIs hold their sessions in a
//!   process that the one Fleetify started started in turn (a launcher's
//!   child, a copy the CLI relaunched itself as): their adapters look a few
//!   generations up ([`leave_out_lineage`]).
//! - Its conversation: an id that a row of Fleetify's own keeps, in
//!   `claude_session_id`, which holds every provider's id. A turn stores it
//!   when it ends, so a first turn's run is told by the other two alone.
//! - The session an agent started for it over ACP, which Fleetify registers
//!   while the agent has it open ([`spawned::SpawnedSession`]). That tells a
//!   first turn's run where the listing names no process, and a run no row
//!   is kept for.
//!
//! So a conversation of Fleetify's own is left out even while a terminal
//! has it open: by its id alone, a terminal that holds it can't be told
//! from Fleetify's own run of it. The Claude adapter tells them by process
//! and lists the terminal, which marks the row open and has its turns
//! refused.

use std::collections::HashSet;
use std::future::Future;

use sqlx::SqlitePool;

use super::spawned::{self, Opened};
use super::{bounded, off_runtime, process, LiveSession, NOT_TERMINAL_LINKED_SQL};

/// What `listing`, the read of what provider `tool` has open, gives
/// without the runs of Fleetify's own ([`leave_out_lineage`]), both within
/// the deadline of a listing ([`bounded`]): the second reads Fleetify's
/// rows, and the round, which waits for every provider, must not wait for a
/// database that is busy any more than for a disk that is slow.
pub(super) async fn list_others<F>(
    tool: &'static str,
    pool: &SqlitePool,
    since: spawned::Since,
    generations: usize,
    listing: F,
) -> Result<Vec<LiveSession>, String>
where
    F: Future<Output = Result<Vec<LiveSession>, String>> + Send + 'static,
{
    let pool = pool.clone();
    bounded(tool, async move {
        leave_out_lineage(&pool, listing.await?, since, generations).await
    })
    .await
}

/// `sessions` without the runs of Fleetify's own: an entry whose process
/// Fleetify registered at any moment since `since`, taken before the
/// listing was read, one whose conversation an agent of Fleetify's started
/// and had open since then, and one whose conversation a row of Fleetify's
/// own keeps ([`kept_by_fleetify`]).
///
/// A conversation an agent of Fleetify's only resumed isn't left out by
/// that: a terminal may have it open beside the agent.
///
/// An error when the rows can't be read: which of the sessions are
/// Fleetify's is unknown then, and so is the listing.
pub(super) async fn leave_out(
    pool: &SqlitePool,
    sessions: Vec<LiveSession>,
    since: spawned::Since,
) -> Result<Vec<LiveSession>, String> {
    leave_out_lineage(pool, sessions, since, 0).await
}

/// `sessions` without the conversations an agent of Fleetify's resumed and
/// had open at any moment since `since`: for a provider that lets one
/// process at a time hold a conversation, and whose listing doesn't name
/// that process. One the agent has open is then held by the agent, and by
/// no terminal.
pub(super) fn leave_out_resumed(
    sessions: Vec<LiveSession>,
    since: spawned::Since,
) -> Vec<LiveSession> {
    sessions
        .into_iter()
        .filter(|session| {
            !spawned::was_session_spawned_since(&session.upstream_id, Opened::Resumed, since)
        })
        .collect()
}

/// [`leave_out`], where the process an entry names may also descend from
/// one Fleetify started: a launcher starts the CLI as its child (npm's
/// `.cmd` shims on Windows), or the CLI relaunches itself as a copy that
/// holds the session. The entry is Fleetify's when its process, or one of
/// the `generations` processes it descends from, was registered since
/// `since` ([`spawned_lineage`]).
///
/// Never for a CLI whose sessions a process of its own holds that serves
/// every client (a gateway, a hub): Fleetify's run may have started that
/// one, and the user's own sessions run in it too.
pub(super) async fn leave_out_lineage(
    pool: &SqlitePool,
    sessions: Vec<LiveSession>,
    since: spawned::Since,
    generations: usize,
) -> Result<Vec<LiveSession>, String> {
    if sessions.is_empty() {
        return Ok(sessions);
    }
    let kept = kept_by_fleetify(pool, sessions.iter().map(|s| s.upstream_id.as_str()))
        .await
        .map_err(|e| format!("could not read which conversations are Fleetify's own: {e}"))?;
    let sessions: Vec<LiveSession> = sessions
        .into_iter()
        .filter(|session| {
            !kept.contains(&session.upstream_id)
                && !spawned::was_session_spawned_since(&session.upstream_id, Opened::Started, since)
        })
        .collect();
    if generations == 0 {
        return Ok(sessions
            .into_iter()
            .filter(|session| !spawned_since(session.pid, since))
            .collect());
    }
    // A parent is read from the system, as the disk is: off the runtime.
    off_runtime(move || {
        sessions
            .into_iter()
            .filter(|session| !spawned_lineage(session.pid, since, generations))
            .collect()
    })
    .await
}

/// The ids among `ids` that a row of Fleetify's own keeps: a row that isn't
/// tied to a session outside Fleetify ([`NOT_TERMINAL_LINKED_SQL`]), of any
/// provider. A row set to Auto keeps the id of whichever provider its last
/// turn ran on.
async fn kept_by_fleetify<'a>(
    pool: &SqlitePool,
    ids: impl Iterator<Item = &'a str>,
) -> sqlx::Result<HashSet<String>> {
    let sql = format!(
        "SELECT 1 FROM sessions WHERE claude_session_id = ? AND {NOT_TERMINAL_LINKED_SQL} LIMIT 1"
    );
    let mut kept = HashSet::new();
    for id in ids {
        let found: Option<i64> = sqlx::query_scalar(&sql)
            .bind(id)
            .fetch_optional(pool)
            .await?;
        if found.is_some() {
            kept.insert(id.to_string());
        }
    }
    Ok(kept)
}

/// Whether `pid` is a process Fleetify started, registered at any moment
/// since `since` ([`spawned::was_spawned_since`]).
fn spawned_since(pid: Option<i64>, since: spawned::Since) -> bool {
    pid.and_then(|pid| u32::try_from(pid).ok())
        .is_some_and(|pid| spawned::was_spawned_since(pid, since))
}

/// Whether `pid`, or one of the `generations` processes it descends from,
/// is a process Fleetify started, registered at any moment since `since`.
/// The walk stops where a parent can't be read or has ended
/// ([`process::parent_of`]): a process that got the ended one's number
/// since, Fleetify's or not, is no ancestor. It stops at the system's
/// first process too.
///
/// This reads the system: call it from a blocking task.
fn spawned_lineage(pid: Option<i64>, since: spawned::Since, generations: usize) -> bool {
    let Some(mut pid) = pid.and_then(|pid| u32::try_from(pid).ok()) else {
        return false;
    };
    for _ in 0..=generations {
        if pid <= 1 {
            return false;
        }
        if spawned::was_spawned_since(pid, since) {
            return true;
        }
        match process::parent_of(pid) {
            Some(parent) if parent != pid => pid = parent,
            _ => return false,
        }
    }
    false
}
