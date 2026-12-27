//! The switches under "Sessions in other apps" in Settings, beside the main
//! one the poller holds ([`poller::FLAG_KEY`]): one per provider adapter
//! ([`ADAPTERS`]), and whether Fleet may know of the sessions open elsewhere.
//!
//! Each is a row in `app_flags`, on until the user turns it off: with
//! nothing stored, an install from before the switch existed works as it
//! did. Like the main one they are the app's, not one user's: there is one
//! set of terminals.
//!
//! No switch reaches the send guard for Claude Code (`guard::check`).
//! Whatever they say, a Claude Code session open elsewhere gets no turn of
//! Fleetify's: nothing dispatches to it, reads it or messages it. For the
//! other providers the guard goes by what the poller found while it
//! watches them (`guard::held_elsewhere`), so a provider whose switch is
//! off, or every provider while the main one is, has none of its turns
//! refused, from the moment the switch is turned off.

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;

use super::{adapter, is_unadopted, poller, ADAPTERS};
use crate::models::session::Session;

/// The `app_flags` key of a provider adapter's switch: this, then the
/// provider as in `sessions.tool` ([`provider_flag_key`]).
pub const PROVIDER_FLAG_PREFIX: &str = "cli_sessions.provider.";

/// The `app_flags` key of "Fleet can see them (read-only)".
pub const FLEET_AWARE_KEY: &str = "cli_sessions.fleet_aware";

/// The `app_flags` key of the switch of `tool`'s adapter.
pub fn provider_flag_key(tool: &str) -> String {
    format!("{PROVIDER_FLAG_PREFIX}{tool}")
}

/// What `app_flags` holds for `key`, as stored.
async fn stored(pool: &SqlitePool, key: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT value FROM app_flags WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await
}

/// Store switch `key` as on or off.
async fn store(pool: &SqlitePool, key: &str, on: bool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO app_flags (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(if on { "1" } else { "0" })
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether a switch is on, from what is stored for it: anything but `0`
/// is, and so is nothing.
fn is_on(stored: Option<&str>) -> bool {
    stored != Some("0")
}

/// The switch of one provider adapter, as Settings lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderSwitch {
    /// The provider, as in `sessions.tool`.
    pub id: &'static str,
    /// Its name, as Settings shows it.
    pub label: &'static str,
    pub enabled: bool,
}

/// The switch of every adapter the backend has, in [`ADAPTERS`]' order. One
/// that can't be read shows on, its default, as the main switch does.
pub async fn provider_switches(pool: &SqlitePool) -> Vec<ProviderSwitch> {
    let mut switches = Vec::with_capacity(ADAPTERS.len());
    for adapter in ADAPTERS {
        let enabled = match stored(pool, &provider_flag_key(adapter.tool)).await {
            Ok(value) => is_on(value.as_deref()),
            Err(e) => {
                tracing::warn!(
                    provider = adapter.tool,
                    "could not read a provider's switch: {e}"
                );
                true
            }
        };
        switches.push(ProviderSwitch {
            id: adapter.tool,
            label: adapter.label,
            enabled,
        });
    }
    switches
}

/// Turn the adapter of provider `tool` on or off. `None` when the backend
/// has no adapter for it, and nothing is stored. The poller reads the switch
/// on its next pass: off, the provider's sessions are no longer listed or
/// mirrored, and its rows that are open elsewhere are closed. The session
/// list leaves its rows out at once ([`leave_out_switched_off`]).
pub async fn set_provider_enabled(
    pool: &SqlitePool,
    tool: &str,
    on: bool,
) -> sqlx::Result<Option<ProviderSwitch>> {
    let Some(adapter) = adapter(tool) else {
        return Ok(None);
    };
    store(pool, &provider_flag_key(adapter.tool), on).await?;
    Ok(Some(ProviderSwitch {
        id: adapter.tool,
        label: adapter.label,
        enabled: on,
    }))
}

/// Whether the adapter of provider `tool` is on, for the poller. Unlike
/// [`provider_switches`], a switch that can't be read is an error, which
/// the poller logs before it goes by the default.
pub(super) async fn provider_enabled(pool: &SqlitePool, tool: &str) -> sqlx::Result<bool> {
    Ok(is_on(
        stored(pool, &provider_flag_key(tool)).await?.as_deref(),
    ))
}

/// The providers whose adapter is turned off ([`provider_enabled`]), in
/// [`ADAPTERS`]' order, for the import loop: it reads none of their rows
/// (`importer::import_tick`). An error when a switch can't be read.
pub(super) async fn providers_off(pool: &SqlitePool) -> sqlx::Result<Vec<&'static str>> {
    let mut off = Vec::new();
    for adapter in ADAPTERS {
        if !provider_enabled(pool, adapter.tool).await? {
            off.push(adapter.tool);
        }
    }
    Ok(off)
}

/// Take the sessions from other apps that are switched off out of `rows`,
/// the session list: all of them while "Show sessions from other apps" is
/// off, and those of a provider while its own switch is.
///
/// They are the rows the poller surfaced that the user has not sent to from
/// Fleetify ([`is_unadopted`]). A row the user continued here is Fleetify's
/// own by then, so it stays. Nothing is written: the rows are listed again
/// once the switch is on. A switch that can't be read counts as on.
pub async fn leave_out_switched_off(pool: &SqlitePool, rows: &mut Vec<Session>) {
    if !rows.iter().any(is_unadopted) {
        return;
    }
    if !poller::enabled(pool).await {
        rows.retain(|s| !is_unadopted(s));
        return;
    }
    match providers_off(pool).await {
        Ok(off) => rows.retain(|s| !(is_unadopted(s) && off.contains(&s.tool.as_str()))),
        Err(e) => tracing::warn!("could not read the providers' switches: {e}"),
    }
}

/// Whether "Fleet can see them (read-only)" is on, as Settings shows it: it
/// is until the user turns it off, and also when it can't be read. What
/// Fleet is told goes by [`fleet_sees_elsewhere`] instead.
pub async fn fleet_aware(pool: &SqlitePool) -> bool {
    stored(pool, FLEET_AWARE_KEY)
        .await
        .map(|value| is_on(value.as_deref()))
        .unwrap_or_else(|e| {
            tracing::warn!("could not read whether Fleet can see the sessions open elsewhere: {e}");
            true
        })
}

/// Turn "Fleet can see them (read-only)" on or off. It takes effect on
/// Fleet's next turn ([`fleet_sees_elsewhere`]).
pub async fn set_fleet_aware(pool: &SqlitePool, on: bool) -> sqlx::Result<()> {
    store(pool, FLEET_AWARE_KEY, on).await
}

/// Whether Fleet may know of the sessions open in other apps right now:
/// "Sessions in other apps" ([`poller::FLAG_KEY`], off too while a new user
/// hasn't been asked) and "Fleet can see them" are both on. When either
/// can't be read, it may not.
///
/// What goes by it: [`super::sessions_open_elsewhere`], and what a message
/// to Fleet or a question to it carries ([`withhold_elsewhere`]).
pub async fn fleet_sees_elsewhere(pool: &SqlitePool) -> bool {
    let shown = poller::read_enabled(pool).await;
    let aware = stored(pool, FLEET_AWARE_KEY).await;
    match (shown, aware) {
        (Ok(shown), Ok(aware)) => shown && is_on(aware.as_deref()),
        (Err(e), _) | (_, Err(e)) => {
            tracing::warn!(
                "could not read whether Fleet may see the sessions open elsewhere, so it doesn't: {e}"
            );
            false
        }
    }
}

/// Take the `elsewhere` list out of the object under `key` in `body` (a chat
/// `send` frame's `fleet_turn`, an Ask Fleet request's `fleet_context`)
/// unless Fleet may see the sessions open elsewhere ([`fleet_sees_elsewhere`]).
/// Whether it took one out.
///
/// The renderer leaves the list out itself while either switch is off, but
/// a window that missed the change would still send it. The switches are
/// read only when there is a list.
pub async fn withhold_elsewhere(pool: &SqlitePool, body: &mut Value, key: &str) -> bool {
    let carries = body
        .get(key)
        .and_then(|held| held.get("elsewhere"))
        .is_some();
    if !carries || fleet_sees_elsewhere(pool).await {
        return false;
    }
    body.get_mut(key)
        .and_then(Value::as_object_mut)
        .is_some_and(|held| held.remove("elsewhere").is_some())
}

/// The most of a request body [`withhold_elsewhere_requests`] reads: what
/// the display-only check before it reads
/// (`session_backends::refuse_display_only_requests`).
const MAX_BODY: usize = 64 * 1024 * 1024;

/// Middleware for the routes the intelligence adds: a JSON body that carries
/// `fleet_context.elsewhere` (the sessions open in other apps, in a question
/// to Fleet) goes on without it unless Fleet may see them
/// ([`withhold_elsewhere`]). Every other body goes on as it came.
pub async fn withhold_elsewhere_requests(
    State(pool): State<SqlitePool>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let mut bytes = bytes;
    if let Ok(mut json) = serde_json::from_slice::<Value>(&bytes) {
        if withhold_elsewhere(&pool, &mut json, "fleet_context").await {
            // What was taken out must not go on after all.
            let Ok(rewritten) = serde_json::to_vec(&json) else {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            };
            parts
                .headers
                .insert(header::CONTENT_LENGTH, HeaderValue::from(rewritten.len()));
            bytes = Bytes::from(rewritten);
        }
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}
