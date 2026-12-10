//! SQLite CRUD for saved connections. Every call is scoped to one owner:
//! `user_id` `None` is the no-auth owner, and it can't see users' rows any
//! more than users can see each other's.

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{FromRow, Row, SqlitePool};

use super::model::{
    ConnKind, ConnectionInput, ConnectionPatch, DefaultMode, Policy, RemoteConnection,
    NAME_MAX_CHARS,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The input failed validation; the message is for the user.
    #[error("{0}")]
    Invalid(String),
    #[error("a server with that name already exists")]
    DuplicateName,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// A session that keeps a connection from being deleted.
#[derive(Debug, Clone, Serialize)]
pub struct SessionRef {
    pub id: String,
    pub title: String,
}

#[derive(Debug)]
pub enum DeleteOutcome {
    Deleted,
    NotFound,
    /// Sessions run on the server or have it attached; nothing was deleted.
    InUse {
        sessions: Vec<SessionRef>,
    },
}

/// A host saved by the old Remote tab (localStorage `fleet:ssh-hosts`).
#[derive(Debug, Clone, Deserialize)]
pub struct LegacyHost {
    pub host: String,
    pub user: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

const COLUMNS: &str = "id, user_id, name, kind, ssh_alias, host, user, port, identity_file, \
                       default_path, default_mode, policy, forward_api_keys, created_at, updated_at";

/// [`COLUMNS`] of the table under `alias` in a join, each named as itself,
/// so a [`RemoteConnection`] reads from the joined row.
pub(super) fn columns_of(alias: &str) -> String {
    COLUMNS
        .split(',')
        .map(|col| {
            let col = col.trim();
            format!("{alias}.{col} AS {col}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// SQLite's extended result code for a UNIQUE constraint failure.
const SQLITE_CONSTRAINT_UNIQUE: &str = "2067";

impl<'r> FromRow<'r, SqliteRow> for RemoteConnection {
    fn from_row(row: &'r SqliteRow) -> sqlx::Result<Self> {
        fn parsed<T: std::str::FromStr<Err = String>>(
            row: &SqliteRow,
            col: &str,
        ) -> sqlx::Result<T> {
            row.try_get::<String, _>(col)?
                .parse()
                .map_err(|e: String| sqlx::Error::ColumnDecode {
                    index: col.into(),
                    source: e.into(),
                })
        }
        let port = row
            .try_get::<Option<i64>, _>("port")?
            .map(u16::try_from)
            .transpose()
            .map_err(|e| sqlx::Error::ColumnDecode {
                index: "port".into(),
                source: e.into(),
            })?;
        Ok(RemoteConnection {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            name: row.try_get("name")?,
            kind: parsed::<ConnKind>(row, "kind")?,
            ssh_alias: row.try_get("ssh_alias")?,
            host: row.try_get("host")?,
            user: row.try_get("user")?,
            port,
            identity_file: row.try_get("identity_file")?,
            default_path: row.try_get("default_path")?,
            default_mode: parsed::<DefaultMode>(row, "default_mode")?,
            policy: parsed::<Policy>(row, "policy")?,
            forward_api_keys: row.try_get("forward_api_keys")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

fn map_unique(e: sqlx::Error) -> StoreError {
    match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some(SQLITE_CONSTRAINT_UNIQUE) => {
            StoreError::DuplicateName
        }
        _ => StoreError::Db(e),
    }
}

/// The owner's connections, by name ignoring case.
pub async fn list(pool: &SqlitePool, user_id: Option<&str>) -> sqlx::Result<Vec<RemoteConnection>> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM remote_connections WHERE user_id IS ? \
         ORDER BY name COLLATE NOCASE, id"
    )))
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn get(
    pool: &SqlitePool,
    user_id: Option<&str>,
    id: &str,
) -> sqlx::Result<Option<RemoteConnection>> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM remote_connections WHERE id = ? AND user_id IS ?"
    )))
    .bind(id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
}

/// Validates and saves a new connection; the name is stored trimmed.
pub async fn insert(
    pool: &SqlitePool,
    user_id: Option<&str>,
    input: &ConnectionInput,
) -> Result<RemoteConnection, StoreError> {
    input.validate().map_err(StoreError::Invalid)?;
    let now = chrono::Utc::now().to_rfc3339();
    let c = RemoteConnection {
        id: uuid::Uuid::new_v4().to_string(),
        user_id: user_id.map(str::to_string),
        name: input.name.trim().to_string(),
        kind: ConnKind::Ssh,
        ssh_alias: input.ssh_alias.clone(),
        host: input.host.clone(),
        user: input.user.clone(),
        port: input.port,
        identity_file: input.identity_file.clone(),
        default_path: input.default_path.clone(),
        default_mode: input.default_mode,
        policy: input.policy,
        forward_api_keys: input.forward_api_keys,
        created_at: now.clone(),
        updated_at: now,
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO remote_connections ({COLUMNS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
    )))
    .bind(&c.id)
    .bind(&c.user_id)
    .bind(&c.name)
    .bind(c.kind.as_str())
    .bind(&c.ssh_alias)
    .bind(&c.host)
    .bind(&c.user)
    .bind(c.port)
    .bind(&c.identity_file)
    .bind(&c.default_path)
    .bind(c.default_mode.as_str())
    .bind(c.policy.as_str())
    .bind(c.forward_api_keys)
    .bind(&c.created_at)
    .bind(&c.updated_at)
    .execute(pool)
    .await
    .map_err(map_unique)?;
    Ok(c)
}

/// Applies `patch` to the owner's connection and validates the result.
/// `Ok(None)` when the owner has no connection with that id.
pub async fn update(
    pool: &SqlitePool,
    user_id: Option<&str>,
    id: &str,
    patch: &ConnectionPatch,
) -> Result<Option<RemoteConnection>, StoreError> {
    let Some(current) = get(pool, user_id, id).await? else {
        return Ok(None);
    };
    let next = patch.apply(&current);
    next.validate().map_err(StoreError::Invalid)?;
    sqlx::query(
        "UPDATE remote_connections SET name = ?, ssh_alias = ?, host = ?, user = ?, port = ?, \
         identity_file = ?, default_path = ?, default_mode = ?, policy = ?, \
         forward_api_keys = ?, updated_at = ? \
         WHERE id = ? AND user_id IS ?",
    )
    .bind(next.name.trim())
    .bind(&next.ssh_alias)
    .bind(&next.host)
    .bind(&next.user)
    .bind(next.port)
    .bind(&next.identity_file)
    .bind(&next.default_path)
    .bind(next.default_mode.as_str())
    .bind(next.policy.as_str())
    .bind(next.forward_api_keys)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(id)
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(map_unique)?;
    Ok(get(pool, user_id, id).await?)
}

/// Deletes the owner's connection unless a session uses it — runs on it
/// (archived sessions included) or has it attached. Leftover attachment rows
/// whose session no longer exists don't block, and go with the connection.
pub async fn delete(
    pool: &SqlitePool,
    user_id: Option<&str>,
    id: &str,
) -> Result<DeleteOutcome, StoreError> {
    let mut tx = pool.begin().await?;
    let exists = sqlx::query("SELECT 1 FROM remote_connections WHERE id = ? AND user_id IS ?")
        .bind(id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?
        .is_some();
    if !exists {
        return Ok(DeleteOutcome::NotFound);
    }
    let sessions: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, title FROM sessions WHERE remote_connection_id = ? \
         UNION \
         SELECT s.id, s.title FROM session_remote_attachments a \
           JOIN sessions s ON s.id = a.session_id \
          WHERE a.connection_id = ? \
         ORDER BY 2, 1",
    )
    .bind(id)
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    if !sessions.is_empty() {
        return Ok(DeleteOutcome::InUse {
            sessions: sessions
                .into_iter()
                .map(|(id, title)| SessionRef { id, title })
                .collect(),
        });
    }
    sqlx::query("DELETE FROM session_remote_attachments WHERE connection_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM remote_connections WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(DeleteOutcome::Deleted)
}

/// One-time import of the old Remote tab's hosts. Returns (imported,
/// skipped): a host is skipped when it's invalid or the owner already has a
/// manual connection to the same user, host and port. The name is the label,
/// else the host; when that name is taken, `user@host` and then
/// `user@host:port`, so two users on one box both come across. Names are
/// clipped to the name limit, which a host name can exceed.
pub async fn import_legacy(
    pool: &SqlitePool,
    user_id: Option<&str>,
    hosts: &[LegacyHost],
) -> Result<(usize, usize), StoreError> {
    let (mut imported, mut skipped) = (0, 0);
    for h in hosts {
        if import_one(pool, user_id, h).await? {
            imported += 1;
        } else {
            skipped += 1;
        }
    }
    Ok((imported, skipped))
}

async fn import_one(
    pool: &SqlitePool,
    user_id: Option<&str>,
    h: &LegacyHost,
) -> Result<bool, StoreError> {
    // The fields first, under a stand-in name: the name is picked below.
    let mut input = ConnectionInput {
        name: "imported".into(),
        ssh_alias: None,
        host: Some(h.host.clone()),
        user: Some(h.user.clone()),
        port: h.port,
        identity_file: h.identity_file.clone().filter(|s| !s.is_empty()),
        default_path: None,
        default_mode: DefaultMode::Run,
        policy: Policy::Ask,
        forward_api_keys: false,
    };
    if input.validate().is_err() {
        return Ok(false);
    }
    let port = h.port.unwrap_or(22);
    let already = sqlx::query(
        "SELECT 1 FROM remote_connections \
         WHERE user_id IS ? AND host = ? COLLATE NOCASE AND user = ? AND COALESCE(port, 22) = ?",
    )
    .bind(user_id)
    .bind(&h.host)
    .bind(&h.user)
    .bind(port)
    .fetch_optional(pool)
    .await?
    .is_some();
    if already {
        return Ok(false);
    }
    let label = h.label.as_deref().map(str::trim).filter(|l| !l.is_empty());
    let candidates = [
        label.map(str::to_string),
        Some(h.host.clone()),
        Some(format!("{}@{}", h.user, h.host)),
        Some(format!("{}@{}:{port}", h.user, h.host)),
    ];
    for name in candidates.into_iter().flatten() {
        input.name = name.chars().take(NAME_MAX_CHARS).collect();
        match insert(pool, user_id, &input).await {
            Ok(_) => return Ok(true),
            Err(StoreError::DuplicateName | StoreError::Invalid(_)) => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::remote::model::{ConnectionInput, ConnectionPatch, DefaultMode, Policy};

    async fn pool() -> SqlitePool {
        crate::db::init_pool("sqlite::memory:").await.expect("pool")
    }

    fn input(name: &str) -> ConnectionInput {
        ConnectionInput {
            name: name.into(),
            ssh_alias: None,
            host: Some("10.0.0.5".into()),
            user: Some("ubuntu".into()),
            port: None,
            identity_file: None,
            default_path: None,
            default_mode: DefaultMode::Run,
            policy: Policy::Ask,
            forward_api_keys: false,
        }
    }

    async fn insert_session(pool: &SqlitePool, id: &str, title: &str, conn: Option<&str>) {
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              permission_mode,session_mode,pinned,order_idx,created_at,budget_used,\
              remote_connection_id) \
             VALUES (?,?,'','','claude-code','claude-code','idle',1,'default','new',0,0,\
                     '2026-01-01T00:00:00Z',0.0,?)",
        )
        .bind(id)
        .bind(title)
        .bind(conn)
        .execute(pool)
        .await
        .expect("insert session");
    }

    #[tokio::test]
    async fn insert_list_update_delete_round_trip() {
        let pool = pool().await;
        let c = insert(&pool, Some("u1"), &input("  Staging  "))
            .await
            .unwrap();
        assert_eq!(c.name, "Staging", "the name is stored trimmed");

        let all = list(&pool, Some("u1")).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, c.id);
        assert_eq!(all[0].default_mode, DefaultMode::Run);
        assert_eq!(all[0].policy, Policy::Ask);
        assert_eq!(all[0].host.as_deref(), Some("10.0.0.5"));
        assert_eq!(all[0].user.as_deref(), Some("ubuntu"));
        assert!(!all[0].forward_api_keys);

        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let patch = ConnectionPatch {
            policy: Some(Policy::ReadOnly),
            ..Default::default()
        };
        let u = update(&pool, Some("u1"), &c.id, &patch)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(u.policy, Policy::ReadOnly);
        let got = get(&pool, Some("u1"), &c.id).await.unwrap().unwrap();
        assert_eq!(got.policy, Policy::ReadOnly);
        assert_eq!(got.created_at, c.created_at);
        let before = chrono::DateTime::parse_from_rfc3339(&c.updated_at).unwrap();
        let after = chrono::DateTime::parse_from_rfc3339(&got.updated_at).unwrap();
        assert!(
            after > before,
            "{} should be after {}",
            got.updated_at,
            c.updated_at
        );

        assert!(matches!(
            delete(&pool, Some("u1"), &c.id).await.unwrap(),
            DeleteOutcome::Deleted
        ));
        assert!(get(&pool, Some("u1"), &c.id).await.unwrap().is_none());
        assert!(matches!(
            delete(&pool, Some("u1"), &c.id).await.unwrap(),
            DeleteOutcome::NotFound
        ));
    }

    #[tokio::test]
    async fn invalid_input_and_patches_are_refused() {
        let pool = pool().await;
        let mut bad = input("x");
        bad.host = Some("-oProxyCommand=evil".into());
        assert!(matches!(
            insert(&pool, None, &bad).await,
            Err(StoreError::Invalid(m)) if m == "That host name isn't valid."
        ));
        let c = insert(&pool, None, &input("x")).await.unwrap();
        let patch = ConnectionPatch {
            default_path: Some(Some("srv/app".into())),
            ..Default::default()
        };
        assert!(matches!(
            update(&pool, None, &c.id, &patch).await,
            Err(StoreError::Invalid(_))
        ));
        assert!(update(&pool, None, "missing", &ConnectionPatch::default())
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn names_are_unique_per_user_ignoring_case() {
        let pool = pool().await;
        insert(&pool, Some("u1"), &input("Staging")).await.unwrap();
        assert!(matches!(
            insert(&pool, Some("u1"), &input("staging")).await,
            Err(StoreError::DuplicateName)
        ));
        assert!(insert(&pool, Some("u2"), &input("staging")).await.is_ok());
        assert!(insert(&pool, None, &input("staging")).await.is_ok());
        assert!(matches!(
            insert(&pool, None, &input("STAGING")).await,
            Err(StoreError::DuplicateName)
        ));

        // Renaming onto a taken name is a duplicate too.
        let other = insert(&pool, Some("u1"), &input("Prod")).await.unwrap();
        let patch = ConnectionPatch {
            name: Some("STAGING".into()),
            ..Default::default()
        };
        assert!(matches!(
            update(&pool, Some("u1"), &other.id, &patch).await,
            Err(StoreError::DuplicateName)
        ));
    }

    #[tokio::test]
    async fn list_is_ordered_by_name_ignoring_case() {
        let pool = pool().await;
        for n in ["beta", "Alpha", "gamma"] {
            insert(&pool, None, &input(n)).await.unwrap();
        }
        let names: Vec<String> = list(&pool, None)
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["Alpha", "beta", "gamma"]);
    }

    #[tokio::test]
    async fn delete_reports_the_sessions_that_use_the_connection() {
        let pool = pool().await;
        let c = insert(&pool, Some("u1"), &input("staging")).await.unwrap();
        insert_session(&pool, "s-run", "Run on staging", Some(&c.id)).await;
        insert_session(&pool, "s-attach", "Attached to staging", None).await;
        sqlx::query(
            "INSERT INTO session_remote_attachments (session_id, connection_id, workdir) \
             VALUES (?, ?, '/srv/app')",
        )
        .bind("s-attach")
        .bind(&c.id)
        .execute(&pool)
        .await
        .unwrap();

        match delete(&pool, Some("u1"), &c.id).await.unwrap() {
            DeleteOutcome::InUse { sessions } => {
                let mut got: Vec<(String, String)> =
                    sessions.into_iter().map(|s| (s.id, s.title)).collect();
                got.sort();
                assert_eq!(
                    got,
                    [
                        ("s-attach".to_string(), "Attached to staging".to_string()),
                        ("s-run".to_string(), "Run on staging".to_string()),
                    ]
                );
            }
            _ => panic!("expected InUse"),
        }
        assert!(get(&pool, Some("u1"), &c.id).await.unwrap().is_some());

        // Archived sessions still count.
        sqlx::query("DELETE FROM session_remote_attachments")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE sessions SET archived_at = '2026-01-02T00:00:00Z' WHERE id = 's-run'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            delete(&pool, Some("u1"), &c.id).await.unwrap(),
            DeleteOutcome::InUse { .. }
        ));
    }

    #[tokio::test]
    async fn delete_clears_attachments_left_by_deleted_sessions() {
        let pool = pool().await;
        let c = insert(&pool, None, &input("staging")).await.unwrap();
        sqlx::query(
            "INSERT INTO session_remote_attachments (session_id, connection_id) \
             VALUES ('gone', ?)",
        )
        .bind(&c.id)
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            delete(&pool, None, &c.id).await.unwrap(),
            DeleteOutcome::Deleted
        ));
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session_remote_attachments")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn users_cannot_see_each_others_connections() {
        let pool = pool().await;
        let c = insert(&pool, Some("u1"), &input("staging")).await.unwrap();
        assert!(get(&pool, Some("u2"), &c.id).await.unwrap().is_none());
        assert!(get(&pool, None, &c.id).await.unwrap().is_none());
        assert!(list(&pool, Some("u2")).await.unwrap().is_empty());
        assert!(list(&pool, None).await.unwrap().is_empty());
        let patch = ConnectionPatch {
            policy: Some(Policy::Full),
            ..Default::default()
        };
        assert!(update(&pool, Some("u2"), &c.id, &patch)
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            delete(&pool, Some("u2"), &c.id).await.unwrap(),
            DeleteOutcome::NotFound
        ));
        assert!(get(&pool, Some("u1"), &c.id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn legacy_import_skips_duplicates_and_invalid_hosts() {
        let pool = pool().await;
        let legacy = |host: &str, label: Option<&str>| LegacyHost {
            host: host.into(),
            user: "ubuntu".into(),
            port: Some(22),
            identity_file: None,
            label: label.map(Into::into),
        };
        let hosts = [
            legacy("10.0.0.5", None),
            legacy("10.0.0.5", Some("again")),
            legacy("-bad", None),
        ];
        assert_eq!(
            import_legacy(&pool, Some("u1"), &hosts).await.unwrap(),
            (1, 2)
        );
        let all = list(&pool, Some("u1")).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "10.0.0.5", "no label: named after the host");
        assert_eq!(all[0].port, Some(22));

        assert_eq!(
            import_legacy(&pool, Some("u1"), &[legacy("10.0.0.6", Some("Prod box"))])
                .await
                .unwrap(),
            (1, 0)
        );
        assert!(list(&pool, Some("u1"))
            .await
            .unwrap()
            .iter()
            .any(|c| c.name == "Prod box" && c.host.as_deref() == Some("10.0.0.6")));

        // A second import of the same list adds nothing.
        assert_eq!(
            import_legacy(&pool, Some("u1"), &hosts).await.unwrap(),
            (0, 3)
        );
    }

    #[tokio::test]
    async fn legacy_import_keeps_two_users_on_one_host() {
        let pool = pool().await;
        let hosts = [
            LegacyHost {
                host: "10.0.0.5".into(),
                user: "ubuntu".into(),
                port: Some(22),
                identity_file: None,
                label: None,
            },
            LegacyHost {
                host: "10.0.0.5".into(),
                user: "root".into(),
                port: Some(22),
                identity_file: None,
                label: None,
            },
        ];
        assert_eq!(import_legacy(&pool, None, &hosts).await.unwrap(), (2, 0));
        let names: Vec<String> = list(&pool, None)
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["10.0.0.5", "root@10.0.0.5"]);
    }

    #[tokio::test]
    async fn legacy_import_takes_a_host_longer_than_a_name() {
        let pool = pool().await;
        let host = format!("{}.compute.example.com", "a".repeat(60));
        let hosts = [LegacyHost {
            host: host.clone(),
            user: "ubuntu".into(),
            port: None,
            identity_file: None,
            label: None,
        }];
        assert_eq!(import_legacy(&pool, None, &hosts).await.unwrap(), (1, 0));
        let c = &list(&pool, None).await.unwrap()[0];
        assert_eq!(c.host.as_deref(), Some(host.as_str()));
        assert_eq!(c.name, host.chars().take(64).collect::<String>());
    }
}
