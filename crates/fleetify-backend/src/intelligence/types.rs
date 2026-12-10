//! The data the app and a [`super::FleetIntelligence`] pass each other.

use serde::{Deserialize, Serialize};

use crate::models::session::Session;
use crate::services::cli_sessions::SessionElsewhere;

/// The features a build has. The renderer hides what is off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Features {
    /// Fleet: its chat, its hub (plan, delegate, analyze) and its turns'
    /// directives.
    pub fleet: bool,
    /// The requests Fleet runs as missions, whose agents report back.
    pub missions: bool,
    /// Auto routing's own decisions (the "Auto" agent and model).
    pub auto_routing: bool,
    /// The prompt enhancer.
    pub prompt_enhancer: bool,
    /// The built-in personas of a new agent.
    pub personas: bool,
    /// Plugin workflows.
    pub workflows: bool,
    /// The image and video studio.
    pub studio: bool,
}

/// Which request (mission) a task belongs to.
pub type MissionId = u64;

/// One agent working on a request, as the briefings of the others name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMember {
    pub target_id: String,
    pub name: String,
    /// The folder it works in.
    pub folder: String,
    /// The task it was given, as its caller wrote it.
    pub task: String,
}

impl TeamMember {
    /// `target` on `task`.
    pub fn of(target: &Session, task: &str) -> Self {
        Self {
            target_id: target.id.clone(),
            name: target.title.clone(),
            folder: target.project_path.clone(),
            task: task.to_string(),
        }
    }
}

/// What a dispatched task's target is given, and the request it serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefedTask {
    /// The task with its briefing.
    pub given: String,
    /// The mission the caller expects it in, if any.
    pub mission: Option<MissionId>,
}

/// A send that hands a session the reports of the tasks it gave out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultsTurn {
    /// The user's request the reports serve.
    pub request: Option<String>,
    /// How many reports the send carries.
    pub count: usize,
}

/// What a Fleet turn asked to read before it answers: the input of the
/// follow-up turn of the same exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp {
    /// The sessions it read.
    pub session_ids: Vec<String>,
    /// What it read, one block per session.
    pub block: String,
}

/// What a message to Fleet carries beside its text: `fleet_turn` in the
/// chat's `send` frame, which [`super::FleetIntelligence::fleet_turn_text`]
/// is given as JSON, and reads with `FleetTurn::deserialize`. It mirrors
/// `FleetTurn` in `ui/src/services/ws/support.ts`.
///
/// A list the frame leaves out reads as empty, so a frame from before the
/// list existed still parses, and keys this doesn't know are ignored.
/// Titles and folders come as the sessions have them: whoever writes them
/// into Fleet's text neutralises their double brackets first
/// (`services::brackets::neutralize`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetTurn {
    /// Whether the user has Fleet act on its own.
    #[serde(default)]
    pub auto_mode: bool,
    /// The sessions Fleet may give work to
    /// (`services::cli_sessions::ROSTER_ELIGIBLE_SQL`).
    #[serde(default)]
    pub roster: Vec<RosterEntry>,
    /// The sessions open in another app right now
    /// (`services::cli_sessions::OPEN_ELSEWHERE_SQL`), for Fleet to know
    /// about and never to use: none of them is in `roster`, and nothing may
    /// dispatch to, read or message one. The renderer leaves the key out
    /// when there is none.
    #[serde(default)]
    pub elsewhere: Vec<SessionElsewhere>,
}

/// One of the sessions Fleet may give work to, as [`FleetTurn::roster`]
/// lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RosterEntry {
    pub title: String,
    pub id: String,
    /// The name of its folder, `none` without one.
    pub project: String,
    /// Its status, `idle` without one.
    pub status: String,
}

/// A rewritten draft.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhancedPrompt {
    pub enhanced: String,
    #[serde(default)]
    pub no_op: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
}

/// A persona a new agent may start as.
#[derive(Debug, Clone, Serialize)]
pub struct Persona {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub system_prompt: &'static str,
    /// MCP server names to start besides the always-on ones.
    pub extra_mcp_servers: &'static [&'static str],
    /// The permission mode it starts in, unless the user picks another.
    pub default_permission_mode: &'static str,
}
