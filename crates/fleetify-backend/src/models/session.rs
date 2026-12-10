use serde::{Deserialize, Serialize};

/// The `sessions.status` values of a Fleetify turn in flight, as an SQL
/// list: `running`, and `waiting` while the turn waits for approval.
pub const TURN_STATUSES_SQL: &str = "('running','waiting')";

/// Whether `status` is one of [`TURN_STATUSES_SQL`].
pub fn is_turn_status(status: &str) -> bool {
    matches!(status, "running" | "waiting")
}

/// `sessions` row. Mirrors `backend/app/models/session.py::Session` exactly.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub project_path: String,
    pub group_path: String,
    pub tool: String,
    pub command: String,
    pub status: String,
    pub parent_id: Option<String>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub use_worktree: bool,
    pub claude_session_id: Option<String>,
    pub model_name: Option<String>,
    pub permission_mode: String,
    pub session_mode: String,
    pub effort: Option<String>,
    pub sandbox: Option<String>,
    pub tool_overrides: Option<String>,
    pub user_id: Option<String>,
    pub pinned: bool,
    pub order_idx: i64,
    pub created_at: String,
    pub last_accessed: Option<String>,
    pub notes: Option<String>,
    pub archived_at: Option<String>,
    pub budget_limit: Option<f64>,
    pub budget_used: f64,
    pub agent_template: Option<String>,
    pub compact_summary: Option<String>,
    pub compact_at: Option<String>,
    pub compacted_message_count: Option<i64>,
    /// Transient: set by the compactor after a /compact so the next turn
    /// reseeds a fresh provider session seeded with the summary, then cleared.
    pub compact_reseed_pending: bool,
    /// Which provider/agent account this session uses. NULL ⇒ the synthetic
    /// System account (real HOME for CLI / legacy keychain key for HTTP).
    pub account_id: Option<String>,
    /// Free-text session rules, materialized as a marked block into the
    /// session's working-directory rule file for its provider. NULL ⇒ none.
    pub session_rules: Option<String>,
    /// Provenance. NULL ⇒ a normal Fleetify-created session. 'cli' and
    /// 'claude-bg' ⇒ created by the poller (services::cli_sessions) for a
    /// Claude Code session it found open in a terminal, or under Claude's
    /// background supervisor.
    pub origin: Option<String>,
    /// Where this session's agent process runs: `host`, `docker-attach`,
    /// `docker-run` or `ssh` (on a saved server). A discriminator rather
    /// than a boolean so `podman`/`wsl` land later without another
    /// migration. Read through [`Session::exec_target`], never directly.
    pub exec_mode: String,
    /// Container the agent execs into. Set for both docker modes; for
    /// `docker-run` it is the container Fleetify provisioned and therefore
    /// owns (and tears down on delete).
    pub container_id: Option<String>,
    /// Working directory INSIDE the container. Distinct from `project_path`,
    /// which stays the host path for `docker-run` so host git keeps working.
    pub container_workdir: Option<String>,
    /// Image to provision from, for `docker-run`. NULL for `docker-attach` —
    /// the user's container already exists and its image is not ours to pick.
    pub container_image: Option<String>,
    /// Tier B of the credential strategy: copy this provider's sign-in file
    /// into the container Fleetify provisions (the column keeps its first
    /// name). Off by default; it carries a host login across the boundary.
    /// Always false for a `compose` source — compose starts its own
    /// services, so no copy is made and pretending otherwise would report
    /// credentials as bridged when nothing crossed.
    pub container_mount_credentials: bool,
    /// Recipe the `docker-run` container comes from: `image` (default),
    /// `dockerfile` (build `container_file`, project as context) or
    /// `compose` (`docker compose up` on `container_file`, exec into
    /// `container_service`). Meaningless for `host`/`docker-attach`.
    pub container_source: String,
    /// Dockerfile or compose file path, relative to `project_path`
    /// (absolute accepted). NULL for the `image` source.
    pub container_file: Option<String>,
    /// Compose service whose container the agent runs in.
    pub container_service: Option<String>,
    /// Who holds this session while it is open outside Fleetify: `terminal`
    /// or `background`. NULL ⇒ not open elsewhere. The poller writes the
    /// `external_*` columns (services::cli_sessions).
    #[serde(default)]
    pub external_where: Option<String>,
    /// What it is doing there: `working`, `idle` or `needs_you`.
    #[serde(default)]
    pub external_state: Option<String>,
    /// Process id of the CLI that holds it.
    #[serde(default)]
    pub external_pid: Option<i64>,
    /// The provider's short id for it, where it has one (a Claude background
    /// session's `id`).
    #[serde(default)]
    pub external_short_id: Option<String>,
    /// Last time the poller saw it open elsewhere. Never cleared, so it also
    /// records that the row was once open in a terminal.
    #[serde(default)]
    pub external_seen_at: Option<String>,
    /// When it stopped being open elsewhere.
    #[serde(default)]
    pub external_closed_at: Option<String>,
    /// Set when the user sends to the row from Fleetify (a continue, a
    /// take-over or a copy). From then on it counts as brought into Fleetify.
    #[serde(default)]
    pub adopted_at: Option<String>,
    /// Set when the user opens the row in Fleetify.
    #[serde(default)]
    pub viewed_at: Option<String>,
    /// Who archived the row: `auto` (the poller's clean-up, not a dismissal)
    /// or `user`. NULL on a row archived before this column existed.
    #[serde(default)]
    pub archived_by: Option<String>,
    /// The provider's transcript file this row's messages are mirrored from.
    #[serde(default)]
    pub transcript_path: Option<String>,
    /// Mirror cursor: how many bytes of the transcript have been read. NULL on
    /// a row that was never imported.
    #[serde(default)]
    pub transcript_offset: Option<i64>,
    /// Mirror cursor: upstream `uuid` of the last conversation entry before
    /// `transcript_offset`, whether or not it became a message of this row.
    /// A later prompt that hangs off any other entry is a rewind.
    #[serde(default)]
    pub transcript_leaf: Option<String>,
    /// The saved server (`remote_connections.id`) an `ssh` session runs
    /// on. NULL for any other session.
    #[serde(default)]
    pub remote_connection_id: Option<String>,
    /// The folder on that server the agent works in. For an `ssh` session
    /// `project_path` holds only the display marker `ssh://<name><workdir>`.
    #[serde(default)]
    pub remote_workdir: Option<String>,
    /// When the row's newest message was written (RFC 3339): for a session
    /// another app writes, what the mirror last copied from it. Not a column:
    /// only the session list reads it (`GET /api/sessions`), for the renderer
    /// to give Fleet the last activity of a session open elsewhere as
    /// `cli_sessions::sessions_open_elsewhere` does. `None` everywhere else,
    /// and on a row without messages, and then left out of the JSON.
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message_at: Option<String>,
}

/// The title of the Fleet hub's own session. Until sessions carry a kind,
/// the title is what tells Fleet's session from an agent's.
pub const FLEET_TITLE: &str = "Staff Agent";

/// Whether a session titled `title` is the Fleet hub's own session. Every
/// check uses this rule (surrounding spaces ignored, case kept); the SQL
/// queries spell it `TRIM(title) = 'Staff Agent'`.
pub fn is_fleet_title(title: &str) -> bool {
    title.trim() == FLEET_TITLE
}

impl Session {
    /// Whether this is the Fleet hub's own session ([`is_fleet_title`]).
    pub fn is_fleet(&self) -> bool {
        is_fleet_title(&self.title)
    }

    /// Where this session's agent runs.
    ///
    /// Reads the columns first and falls back to parsing `project_path`, so a
    /// row written before migration 0014 — or by an older build against the
    /// same DB — still resolves rather than silently becoming a host session.
    pub fn exec_target(&self) -> crate::services::exec_target::ExecTarget {
        use crate::services::exec_target::ExecTarget;
        match (self.exec_mode.as_str(), self.container_id.as_deref()) {
            ("docker-attach" | "docker-run", Some(id)) => ExecTarget::Container {
                id: id.to_string(),
                workdir: self
                    .container_workdir
                    .clone()
                    .filter(|w| !w.is_empty())
                    .unwrap_or_else(|| "/".into()),
            },
            // Columns say container but no id was recorded — a half-written
            // row. Refuse rather than silently running on the host, which is
            // the whole failure mode `exec_target` exists to prevent.
            (mode, None) if mode.starts_with("docker") => ExecTarget::Unsupported(
                "This session is set to run in a container but has no container recorded. \
                 Re-pick the container from the session toolbar."
                    .into(),
            ),
            // A server session runs only where its columns say. Without
            // them it refuses: its `project_path` is a display marker, not a
            // place to run.
            ("ssh", _) => match (
                self.remote_connection_id.as_deref(),
                self.remote_workdir.as_deref(),
            ) {
                (Some(id), Some(workdir)) if !id.is_empty() && !workdir.is_empty() => {
                    ExecTarget::Ssh {
                        connection_id: id.to_string(),
                        workdir: workdir.to_string(),
                    }
                }
                _ => ExecTarget::Unsupported(crate::services::exec_target::SSH_UNTIED.into()),
            },
            _ => crate::services::exec_target::parse(&self.project_path),
        }
    }

    /// Whether this session's agent runs on a saved server (`exec_mode`
    /// `ssh`), whether or not its target resolves.
    pub fn runs_on_server(&self) -> bool {
        self.exec_mode == "ssh"
    }

    /// True when host-side filesystem work — git, worktree carving, rule-file
    /// writes — applies to this session.
    ///
    /// Note this is NOT the negation of "runs in a container": a `docker-run`
    /// session bind-mounts a host checkout, so host git is exactly right for
    /// it. Only `docker-attach` (files live inside a container we did not
    /// create) and unexecutable targets are excluded.
    pub fn has_host_workspace(&self) -> bool {
        if self.exec_mode == "docker-run" {
            return crate::services::exec_target::is_host_path(&self.project_path);
        }
        matches!(
            self.exec_target(),
            crate::services::exec_target::ExecTarget::Local
        )
    }
}

/// POST /api/sessions body. Defaults mirror `SessionCreate` in Python.
#[derive(Debug, Clone, Deserialize)]
pub struct SessionCreate {
    pub title: String,
    #[serde(default)]
    pub project_path: String,
    #[serde(default = "default_tool")]
    pub tool: String,
    #[serde(default)]
    pub group_path: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default = "default_perm")]
    pub permission_mode: String,
    #[serde(default = "default_session_mode")]
    pub session_mode: String,
    #[serde(default)]
    pub claude_session_id: Option<String>,
    #[serde(default = "default_true")]
    pub use_worktree: bool,
    #[serde(default)]
    pub agent_template: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    /// Provenance marker (see `Session::origin`). The UI never sets this; only
    /// the poller passes 'cli' or 'claude-bg'. NULL for UI creates.
    #[serde(default)]
    pub origin: Option<String>,
    /// Reasoning effort the session starts at (low … max … ultra_code).
    /// Persisted at creation so a new session can carry the user's last-used
    /// effort. NULL ⇒ the composer falls back to its default.
    #[serde(default)]
    pub effort: Option<String>,
    /// Git-mode branch pick: when `use_worktree` is on, the carved worktree
    /// checks out THIS branch (instead of an auto `fleet/…` one). Not
    /// persisted — consumed once by `attach_git_setup` at create time.
    /// Worktree-off sessions never need it (the composer clones `--branch`).
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Execution target, orthogonal to the source (Local / Git). Absent →
    /// `host`, unless `project_path` carries a `docker://` marker, in which
    /// case `create_session` derives `docker-attach` from it so the pre-0014
    /// composer flow keeps working.
    #[serde(default)]
    pub exec_mode: Option<String>,
    #[serde(default)]
    pub container_id: Option<String>,
    #[serde(default)]
    pub container_workdir: Option<String>,
    #[serde(default)]
    pub container_image: Option<String>,
    #[serde(default)]
    pub container_mount_credentials: Option<bool>,
    /// `image` | `dockerfile` | `compose`. Absent → `image`.
    #[serde(default)]
    pub container_source: Option<String>,
    #[serde(default)]
    pub container_file: Option<String>,
    #[serde(default)]
    pub container_service: Option<String>,
    /// With `exec_mode` `ssh`: the saved server the agent runs on.
    #[serde(default)]
    pub remote_connection_id: Option<String>,
    /// With `exec_mode` `ssh`: the absolute folder on that server.
    #[serde(default)]
    pub remote_workdir: Option<String>,
}

/// PATCH /api/sessions/{id} body. All optional (partial update).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct SessionUpdate {
    pub title: Option<String>,
    pub group_path: Option<String>,
    pub pinned: Option<bool>,
    pub order_idx: Option<i64>,
    pub notes: Option<String>,
    pub model_name: Option<String>,
    pub permission_mode: Option<String>,
    pub effort: Option<String>,
    pub sandbox: Option<String>,
    pub tool_overrides: Option<String>,
    pub project_path: Option<String>,
    pub tool: Option<String>,
    pub claude_session_id: Option<String>,
    pub use_worktree: Option<bool>,
    pub account_id: Option<String>,
    pub exec_mode: Option<String>,
    // The container fields can be cleared: JSON `null` is `Some(None)` (set
    // the column to NULL), an absent field is `None` (leave it). As plain
    // `Option`s a `null` read as "absent", so "Run locally" or a new recipe
    // left the old container id in place to be reused.
    #[serde(default, deserialize_with = "nullable")]
    pub container_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub container_workdir: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub container_image: Option<Option<String>>,
    pub container_mount_credentials: Option<bool>,
    pub container_source: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub container_file: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub container_service: Option<Option<String>>,
    // The server a session runs on, set with `exec_mode` `ssh`. Leaving
    // `ssh` clears both, whatever the body says.
    #[serde(default, deserialize_with = "nullable")]
    pub remote_connection_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub remote_workdir: Option<Option<String>>,
}

impl SessionUpdate {
    /// Whether this update changes what the session's container is built
    /// from (its source, image, Dockerfile or compose service).
    pub fn changes_container_recipe(&self) -> bool {
        self.container_source.is_some()
            || self.container_image.is_some()
            || self.container_file.is_some()
            || self.container_service.is_some()
    }
}

/// A field that tells "absent" (`None`) from an explicit `null`
/// (`Some(None)`).
fn nullable<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// `groups` row. Mirrors `Group` in Python.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Group {
    pub path: String,
    pub name: String,
    pub parent_path: Option<String>,
    pub order_idx: i64,
    pub default_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroupCreate {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub parent_path: Option<String>,
}

fn default_tool() -> String {
    "claude-code".into()
}
fn default_perm() -> String {
    "default".into()
}
fn default_session_mode() -> String {
    "new".into()
}
fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fleet_title_ignores_surrounding_spaces_but_not_case() {
        assert!(is_fleet_title("Staff Agent"));
        assert!(is_fleet_title("  Staff Agent "));
        assert!(!is_fleet_title("staff agent"));
        assert!(!is_fleet_title("Staff Agent 2"));
        assert!(!is_fleet_title(""));
    }

    #[test]
    fn session_create_defaults_match_python() {
        let sc: SessionCreate = serde_json::from_str(r#"{"title":"x"}"#).unwrap();
        assert_eq!(sc.tool, "claude-code");
        assert_eq!(sc.permission_mode, "default");
        assert_eq!(sc.session_mode, "new");
        assert!(sc.use_worktree);
        assert_eq!(sc.project_path, "");
        assert!(sc.agent_template.is_none());
    }

    #[test]
    fn session_update_is_all_optional() {
        let su: SessionUpdate = serde_json::from_str(r#"{"pinned":true}"#).unwrap();
        assert_eq!(su.pinned, Some(true));
        assert!(su.title.is_none());
    }

    /// Round-trip: create a session row, PATCH sandbox + tool_overrides via
    /// raw SQL (mirrors the `set!` macro in routers/sessions.rs), then
    /// re-read with `SELECT *` + `FromRow` and assert the values persisted.
    #[tokio::test]
    async fn sandbox_and_tool_overrides_round_trip() {
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");

        // Insert a minimal session row (mirrors the session_migrations helper).
        let id = "test-sandbox-rt-01";
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              permission_mode,session_mode,pinned,order_idx,created_at,budget_used) \
             VALUES (?,?,'','','claude-code','claude-code','idle',1,'default','new',0,0,\
                     '2026-01-01T00:00:00Z',0.0)",
        )
        .bind(id)
        .bind("Sandbox RT session")
        .execute(&pool)
        .await
        .expect("insert session row");

        // Verify both columns default to NULL.
        let before = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("fetch before patch");
        assert!(before.sandbox.is_none(), "sandbox should start NULL");
        assert!(
            before.tool_overrides.is_none(),
            "tool_overrides should start NULL"
        );

        // PATCH sandbox.
        sqlx::query("UPDATE sessions SET sandbox = ? WHERE id = ?")
            .bind("docker")
            .bind(id)
            .execute(&pool)
            .await
            .expect("patch sandbox");

        // PATCH tool_overrides.
        let matrix = r#"{"bash":{"allow":true},"edit":{"allow":false}}"#;
        sqlx::query("UPDATE sessions SET tool_overrides = ? WHERE id = ?")
            .bind(matrix)
            .bind(id)
            .execute(&pool)
            .await
            .expect("patch tool_overrides");

        // Re-read and assert.
        let after = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("fetch after patch");
        assert_eq!(after.sandbox.as_deref(), Some("docker"));
        assert_eq!(after.tool_overrides.as_deref(), Some(matrix));
    }

    /// Migration 0010 adds compact_reseed_pending (INTEGER NOT NULL DEFAULT 0).
    /// Verify it defaults to false and round-trips through FromRow as a bool.
    #[tokio::test]
    async fn compact_reseed_pending_round_trip() {
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");
        let id = "test-reseed-rt-01";
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              permission_mode,session_mode,pinned,order_idx,created_at,budget_used) \
             VALUES (?,?,'','','claude-code','claude-code','idle',1,'default','new',0,0,\
                     '2026-01-01T00:00:00Z',0.0)",
        )
        .bind(id)
        .bind("Reseed RT session")
        .execute(&pool)
        .await
        .expect("insert session row");

        // Defaults to false.
        let before = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("fetch before");
        assert!(!before.compact_reseed_pending);

        // Compactor sets it to 1.
        sqlx::query("UPDATE sessions SET compact_reseed_pending = 1 WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await
            .expect("set flag");
        let after = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("fetch after");
        assert!(after.compact_reseed_pending);
    }
}
