//! Servers attached to a session: the agent of a session running here gets
//! `server_<slug>__<tool>` tools that act on each of them. A session keeps
//! its attachments in `session_remote_attachments`; each one is one of the
//! owner's saved connections, with the folder its tools start in.
//!
//! A slug names a server in the tool names: `[a-z0-9_]`, at most
//! [`SLUG_MAX`] characters, unique in the session. The endpoint that serves
//! a server's tools to a CLI agent checks [`server_token`].

use std::collections::HashSet;
use std::fmt::Write as _;

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use sqlx::{FromRow, Row, SqliteConnection, SqlitePool};

use super::model::{is_absolute_remote_path, Policy, RemoteConnection};
use super::store::columns_of;

/// Longest slug.
pub const SLUG_MAX: usize = 24;
/// The slug of a name with nothing usable in it.
const SLUG_FALLBACK: &str = "server";

const NOT_YOURS: &str = "That server isn't one of yours.";
const TWICE: &str = "Each server can be attached once.";
const NOT_ABSOLUTE: &str = "Use an absolute folder path on the server.";

/// A server attached to a session: the connection, the folder its tools
/// start in (its home when none), and its slug in the session's tool names.
#[derive(Clone, Debug)]
pub struct AttachedServer {
    pub connection: RemoteConnection,
    pub workdir: Option<String>,
    pub slug: String,
}

/// One attachment in a `PUT /sessions/{id}/remote-attachments` body.
#[derive(Clone, Debug, Deserialize)]
pub struct AttachmentInput {
    pub connection_id: String,
    #[serde(default)]
    pub workdir: Option<String>,
}

/// An attachment as the renderer sees it.
#[derive(Clone, Debug, Serialize)]
pub struct AttachmentView {
    pub connection_id: String,
    pub name: String,
    pub slug: String,
    pub workdir: Option<String>,
    pub policy: Policy,
}

impl From<&AttachedServer> for AttachmentView {
    fn from(s: &AttachedServer) -> Self {
        Self {
            connection_id: s.connection.id.clone(),
            name: s.connection.name.clone(),
            slug: s.slug.clone(),
            workdir: s.workdir.clone(),
            policy: s.connection.policy,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AttachError {
    /// The attachments failed validation; the message is for the user.
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// `name` as a slug: lowercase, each run of characters outside `[a-z0-9]`
/// one `_`, no `_` at either end, at most [`SLUG_MAX`] characters;
/// `server` when nothing is left. Letters outside ASCII drop out.
pub fn slugify(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    // ASCII only, so any byte index is a char boundary.
    let cut = trimmed[..trimmed.len().min(SLUG_MAX)].trim_end_matches('_');
    if cut.is_empty() {
        SLUG_FALLBACK.to_owned()
    } else {
        cut.to_owned()
    }
}

/// Slugs for `names`, in their order: a slug already taken gets `_2`,
/// `_3`, … with its base shortened to keep it within [`SLUG_MAX`].
fn unique_slugs<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut taken = HashSet::new();
    names
        .into_iter()
        .map(|name| {
            let base = slugify(name);
            let mut slug = base.clone();
            let mut n = 2u32;
            while taken.contains(&slug) {
                let suffix = format!("_{n}");
                let room = SLUG_MAX.saturating_sub(suffix.len());
                let stem = base[..base.len().min(room)].trim_end_matches('_');
                slug = format!("{stem}{suffix}");
                n += 1;
            }
            taken.insert(slug.clone());
            slug
        })
        .collect()
}

/// The servers attached to session `session_id` that are `user_id`'s, by
/// name ignoring case, each with its slug. An attachment to a connection
/// that isn't theirs is left out.
pub async fn load_for_session(
    pool: &SqlitePool,
    session_id: &str,
    user_id: Option<&str>,
) -> sqlx::Result<Vec<AttachedServer>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {}, a.workdir AS attach_workdir \
         FROM session_remote_attachments a \
         JOIN remote_connections c ON c.id = a.connection_id \
         WHERE a.session_id = ? AND c.user_id IS ? \
         ORDER BY c.name COLLATE NOCASE, c.id",
        columns_of("c")
    )))
    .bind(session_id)
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut servers = Vec::with_capacity(rows.len());
    for row in &rows {
        let connection = RemoteConnection::from_row(row)?;
        let workdir: Option<String> = row.try_get("attach_workdir")?;
        servers.push((connection, workdir));
    }
    let slugs = unique_slugs(servers.iter().map(|(c, _)| c.name.as_str()));
    Ok(servers
        .into_iter()
        .zip(slugs)
        .map(|((connection, workdir), slug)| AttachedServer {
            connection,
            workdir,
            slug,
        })
        .collect())
}

/// Makes `items` the servers attached to session `session_id`, in place of
/// the ones before, and returns them as [`load_for_session`] does. Each
/// must be one of `user_id`'s connections, attached once, with an absolute
/// folder if any (an empty one counts as none). Nothing changes when one
/// fails.
pub async fn replace(
    pool: &SqlitePool,
    session_id: &str,
    user_id: Option<&str>,
    items: &[AttachmentInput],
) -> Result<Vec<AttachedServer>, AttachError> {
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(items.len());
    for item in items {
        if !seen.insert(item.connection_id.as_str()) {
            return Err(AttachError::Invalid(TWICE.into()));
        }
        let workdir = item.workdir.as_deref().filter(|w| !w.is_empty());
        if workdir.is_some_and(|w| !is_absolute_remote_path(w)) {
            return Err(AttachError::Invalid(NOT_ABSOLUTE.into()));
        }
        rows.push((item.connection_id.as_str(), workdir));
    }

    let mut tx = pool.begin().await?;
    for (connection_id, _) in &rows {
        let mine = sqlx::query("SELECT 1 FROM remote_connections WHERE id = ? AND user_id IS ?")
            .bind(connection_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
        if mine.is_none() {
            return Err(AttachError::Invalid(NOT_YOURS.into()));
        }
    }
    delete_for_session(&mut tx, session_id).await?;
    for (connection_id, workdir) in &rows {
        sqlx::query(
            "INSERT INTO session_remote_attachments (session_id, connection_id, workdir) \
             VALUES (?, ?, ?)",
        )
        .bind(session_id)
        .bind(connection_id)
        .bind(workdir)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    load_for_session(pool, session_id, user_id)
        .await
        .map_err(AttachError::from)
}

/// Drops every attachment of session `session_id`: the session is being
/// deleted.
pub async fn delete_for_session(conn: &mut SqliteConnection, session_id: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM session_remote_attachments WHERE session_id = ?")
        .bind(session_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// The bearer token of the endpoint serving connection `connection_id`'s
/// tools to session `session_id`: the lowercase hex of
/// HMAC-SHA256(`secret`, `"{session_id}|{connection_id}"`).
pub fn server_token(secret: &str, session_id: &str, connection_id: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(session_id.as_bytes());
    mac.update(b"|");
    mac.update(connection_id.as_bytes());
    let digest = mac.finalize().into_bytes();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}
