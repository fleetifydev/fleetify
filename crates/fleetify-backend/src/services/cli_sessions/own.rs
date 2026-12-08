//! The runs of Fleetify's own that a provider may list like sessions
//! someone has open, and which every adapter but Claude Code's leaves out
//! of its listing ([`leave_out`]).
//!
//! Fleetify runs the providers' CLIs itself, over their agent protocols.
//! Read as a session someone has open, such a run would get a row of its
//! own beside the row it runs for, or mark that row as open elsewhere. Two
//! things tell a run of Fleetify's:
//!
//! - Its process, where the listing names one: a pid Fleetify registered
//!   when it started it ([`spawned`]).
//! - Its conversation: an id that a row of Fleetify's own keeps, in
//!   `claude_session_id`, which holds every provider's id. A turn stores it
//!   when it ends, so a first turn's run is told by its process alone.
//!
//! So a conversation of Fleetify's own is left out even while a terminal
//! has it open: by its id alone, a terminal that holds it can't be told
//! from Fleetify's own run of it. The Claude adapter tells them by process
//! and lists the terminal, which marks the row open and has its turns
//! refused.

use std::collections::HashSet;

use sqlx::SqlitePool;

use super::{spawned, LiveSession, NOT_TERMINAL_LINKED_SQL};

/// `sessions` without the runs of Fleetify's own: an entry whose process
/// Fleetify registered at any moment since `since`, taken before the
/// listing was read, and one whose conversation a row of Fleetify's own
/// keeps ([`kept_by_fleetify`]).
///
/// An error when the rows can't be read: which of the sessions are
/// Fleetify's is unknown then, and so is the listing.
pub(super) async fn leave_out(
    pool: &SqlitePool,
    sessions: Vec<LiveSession>,
    since: spawned::Since,
) -> Result<Vec<LiveSession>, String> {
    if sessions.is_empty() {
        return Ok(sessions);
    }
    let kept = kept_by_fleetify(pool, sessions.iter().map(|s| s.upstream_id.as_str()))
        .await
        .map_err(|e| format!("could not read which conversations are Fleetify's own: {e}"))?;
    Ok(sessions
        .into_iter()
        .filter(|session| {
            !kept.contains(&session.upstream_id) && !spawned_since(session.pid, since)
        })
        .collect())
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
