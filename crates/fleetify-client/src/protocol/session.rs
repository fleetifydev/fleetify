//! The rows and bodies of the session routes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::docker::ContainerRecipe;

/// What a folder has changed (`/api/fs/git/diff`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GitDiff {
    /// A unified diff.
    pub diff: String,
    /// `working`, `branch` or `empty`.
    pub scope: Option<String>,
    pub base_branch: Option<String>,
    /// How many new files are too many to be in it.
    pub untracked_left: usize,
}

/// The end of what a command wrote that an agent left running.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TaskOutput {
    pub text: String,
    /// There was more of it before.
    #[serde(default)]
    pub truncated: bool,
}

/// Whether another backend runs the session, and this one only passes on what
/// it says.
pub fn is_display_only(session_id: &str) -> bool {
    session_id.contains('~')
}

/// A session, as the list and the create route answer it. Times are RFC 3339.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    /// The folder it works in, or a marker of where that is
    /// (`ssh://<server><folder>`).
    pub project_path: String,
    pub group_path: String,
    /// The agent that runs it (`claude-code`, `codex-cli`, …).
    pub tool: String,
    pub command: String,
    /// `stopped`, `running`, `waiting` while a turn waits for approval, `idle`,
    /// `error`, …
    pub status: String,
    pub parent_id: Option<String>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub use_worktree: bool,
    /// The agent's own ID of the conversation.
    pub claude_session_id: Option<String>,
    pub model_name: Option<String>,
    pub permission_mode: String,
    pub session_mode: String,
    pub effort: Option<String>,
    pub sandbox: Option<String>,
    /// Per-session tool permissions, as a JSON object's text.
    pub tool_overrides: Option<String>,
    pub user_id: Option<String>,
    pub pinned: bool,
    pub order_idx: i64,
    pub created_at: String,
    pub last_accessed: Option<String>,
    pub notes: Option<String>,
    /// Set while it is archived.
    pub archived_at: Option<String>,
    pub budget_limit: Option<f64>,
    pub budget_used: f64,
    pub agent_template: Option<String>,
    pub compact_summary: Option<String>,
    pub compact_at: Option<String>,
    pub compacted_message_count: Option<i64>,
    pub compact_reseed_pending: bool,
    /// The account its agent uses. `None` for the system's own sign-in.
    pub account_id: Option<String>,
    pub session_rules: Option<String>,
    /// `cli` or `claude-bg` for a session found running outside the app.
    pub origin: Option<String>,
    /// Where its agent runs: `host`, `docker-attach`, `docker-run` or `ssh`.
    pub exec_mode: String,
    pub container_id: Option<String>,
    pub container_workdir: Option<String>,
    pub container_image: Option<String>,
    pub container_mount_credentials: bool,
    pub container_source: String,
    pub container_file: Option<String>,
    pub container_service: Option<String>,
    /// Who holds it while it is open outside the app: `terminal` or
    /// `background`.
    pub external_where: Option<String>,
    /// What it does there: `working`, `idle` or `needs_you`.
    pub external_state: Option<String>,
    pub external_pid: Option<i64>,
    pub external_short_id: Option<String>,
    pub external_seen_at: Option<String>,
    pub external_closed_at: Option<String>,
    pub adopted_at: Option<String>,
    pub viewed_at: Option<String>,
    pub archived_by: Option<String>,
    pub transcript_path: Option<String>,
    pub transcript_offset: Option<i64>,
    pub transcript_leaf: Option<String>,
    pub remote_connection_id: Option<String>,
    pub remote_workdir: Option<String>,
    /// When its newest message was written. Only in the list of sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message_at: Option<String>,
}

impl Session {
    /// Whether it goes with one of an agent's own command line: found there,
    /// or seen open there at least once.
    pub fn is_linked(&self) -> bool {
        matches!(self.origin.as_deref(), Some("cli" | "claude-bg"))
            || self.external_seen_at.is_some()
    }
}

/// One message of a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub session_id: String,
    /// `user`, `assistant` or `system`.
    pub role: String,
    /// Its content blocks, as a JSON array's text.
    pub content: String,
    pub model: Option<String>,
    /// The tokens it used, as a JSON object's text.
    pub usage_json: Option<String>,
    pub cost_usd: f64,
    /// When it was written; what `Client::messages` takes as `before`.
    pub timestamp: String,
}

/// One message as the session's agent kept it, for `Client::agent_history`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentMessage {
    pub id: String,
    /// `user` or `assistant`.
    pub role: String,
    /// Its content blocks.
    #[serde(default)]
    pub content: Vec<Value>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub timestamp: String,
}

/// What a session is created with. The backend fills in the rest.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct NewSession {
    pub title: String,
    /// The folder its agent works in.
    pub project_path: String,
    /// The agent (`claude-code`, `codex-cli`, …).
    pub tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    /// Whether the agent works in a git worktree of its own.
    pub use_worktree: bool,
    /// The branch that worktree starts from. The repository's own without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The agent's own conversation to go on with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_session_id: Option<String>,
    /// The ready-made agent it starts as.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_template: Option<String>,
    /// Where its agent runs, unless that is here.
    #[serde(flatten)]
    pub runs_at: Option<RunsAt>,
}

/// Where the agent of a session runs, if not on this computer itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "exec_mode")]
pub enum RunsAt {
    /// On a server.
    #[serde(rename = "ssh")]
    Server {
        remote_connection_id: String,
        /// The folder there.
        remote_workdir: String,
    },
    /// In a container that Fleetify starts, which has the session's folder.
    #[serde(rename = "docker-run")]
    Container(ContainerRecipe),
}

/// Where a session that is there already works from now on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "exec_mode")]
pub enum NewPlace {
    /// In a folder of this computer's.
    #[serde(rename = "host")]
    Here { project_path: String },
    #[serde(rename = "ssh")]
    Server {
        remote_connection_id: String,
        /// The folder there.
        remote_workdir: String,
    },
    /// In one of the user's containers, which the folder names.
    #[serde(rename = "docker-attach")]
    InContainer { project_path: String },
    /// In a container that Fleetify starts, which has this folder.
    #[serde(rename = "docker-run")]
    Container {
        project_path: String,
        #[serde(flatten)]
        recipe: ContainerRecipe,
    },
}

/// A repository that was cloned to this computer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Cloned {
    pub path: String,
}

/// A session that has a new worktree, after a pull request was merged.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NextRound {
    /// The branch it had until now, which is gone from this computer.
    #[serde(default)]
    pub removed_branch: String,
}

/// The branches a repository has where it comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RemoteBranches {
    pub default_branch: Option<String>,
    #[serde(default)]
    pub branches: Vec<String>,
}

/// A conversation that Claude Code's own command line kept.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeptConversation {
    pub session_id: String,
    #[serde(default)]
    pub summary: String,
    /// When it was last written to.
    #[serde(default)]
    pub updated_at: String,
    /// The folder of the account it belongs to, for one that isn't the
    /// system's.
    #[serde(default)]
    pub account_label: Option<String>,
    #[serde(default)]
    pub project_path: Option<String>,
}

/// What to change of a session. What is `None` stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SessionChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    /// Its place in the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_idx: Option<i64>,
    /// The agent that runs it from its next message on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// `Some(None)` leaves it to the agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Option<String>>,
    /// Which tools it may use, as [`Session::tool_overrides`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_overrides: Option<String>,
}

impl SessionChange {
    /// Makes the change to `session`.
    pub fn apply(&self, session: &mut Session) {
        fn put<T: Clone>(to: &mut T, from: &Option<T>) {
            if let Some(from) = from {
                to.clone_from(from);
            }
        }
        put(&mut session.title, &self.title);
        put(&mut session.pinned, &self.pinned);
        put(&mut session.order_idx, &self.order_idx);
        put(&mut session.tool, &self.tool);
        put(&mut session.permission_mode, &self.permission_mode);
        put(&mut session.sandbox, &self.sandbox);
        put(
            &mut session.tool_overrides,
            &self.tool_overrides.clone().map(Some),
        );
        put(&mut session.model_name, &self.model_name.clone().map(Some));
        put(&mut session.effort, &self.effort.clone().map(Some));
    }
}

/// A session's new status, as the status stream says it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StatusChange {
    pub session_id: String,
    pub status: String,
}

/// What the stop route answers.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Stopped {
    pub ok: bool,
    pub status: String,
    /// Whether this stop had been carried out before, under the same ID.
    #[serde(default)]
    pub duplicate: bool,
}
