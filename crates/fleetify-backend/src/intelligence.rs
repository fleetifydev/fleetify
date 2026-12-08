//! The seam between the app and the logic that makes Fleet smart.
//!
//! The app (sessions, agents, bridges, routing plumbing) calls one
//! [`FleetIntelligence`] for everything that is a decision or a prompt of
//! Fleet's: its orchestrator prompt, what a Fleet turn's answer asks for, the
//! briefings of the tasks it gives out, memory, Auto routing, the prompt
//! enhancer and the built-in personas. [`BasicIntelligence`] is the build
//! without that logic: the app and its agents work, Fleet's features don't.
//!
//! Whoever starts the backend picks the implementation (`ServeOptions`), and
//! it is installed for the process ([`install`]). Handlers read it from
//! `AppState`; code without the state reads [`installed`]. Nothing here
//! depends on the desktop shell.

use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use axum::Router;
use fleetify_session_runtime::{Emitter, Supervisor};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::app_state::AppState;
use crate::models::session::Session;
use crate::services::routing::persist::RoutingResolution;
use crate::services::routing::traits::{AgentKind, DecisionRouter};

mod basic;
mod passthrough;
mod send_text;
mod types;

pub use basic::BasicIntelligence;
pub use passthrough::PassthroughRouter;
pub use send_text::send_text;
pub use types::{
    BriefedTask, EnhancedPrompt, Features, FleetTurn, FollowUp, MissionId, Persona, ResultsTurn,
    RosterEntry, TeamMember,
};

/// The agent Auto runs on without Fleet's routing, and a new session that
/// names none.
pub const DEFAULT_TOOL: &str = "claude-code";

/// The marker on the app's own turn that hands a session what its last
/// turn asked to read ([`FleetIntelligence::follow_up_text`] starts the text
/// with it). The message is stored with it, for the renderer to show as one
/// line, and the agent gets the text without it.
pub const AGENT_HISTORY_MARKER: &str = "[fleet:agent-history]";

/// The marker on the app's own turn that hands a session the reports of the
/// tasks it gave out. Stored and shown like [`AGENT_HISTORY_MARKER`]'s.
pub const AGENT_RESULTS_MARKER: &str = "[fleet:agent-results]";

/// The marker on the app's own turn that hands a session a message from
/// another agent (`services::agent_messages`). Stored with it, for the
/// renderer to show the message as one from that agent; the agent gets the
/// text without it.
pub const AGENT_MESSAGE_MARKER: &str = "[fleet:agent-message]";

/// Everything the app asks of Fleet's logic, by concern. Each method's
/// default is what the build without that logic does
/// ([`BasicIntelligence`]), so the app never checks which build it runs in,
/// beyond [`features`](Self::features).
#[async_trait]
pub trait FleetIntelligence: Send + Sync + 'static {
    // ── What this build offers ─────────────────────────────────────────

    /// The features this build has, for the renderer to show or hide.
    fn features(&self) -> Features {
        Features::default()
    }

    /// The plan Fleet is offered under, which the renderer shows beside it:
    /// `"early_access"` for free for now, ahead of a paid plan. `None`, the
    /// default, shows nothing.
    fn fleet_plan(&self) -> Option<&'static str> {
        None
    }

    /// The API routes this build adds under `/api` (the Fleet hub's
    /// analyze, chat, plan and delegate; workflows; studio). Empty in the
    /// basic build, where those paths answer 404.
    fn routes(&self) -> Router<AppState> {
        Router::new()
    }

    // ── Fleet's prompts ────────────────────────────────────────────────

    /// The system prompt the Fleet session's agent starts each turn with.
    async fn fleet_prompt(&self, _st: &AppState, _session: &Session) -> String {
        String::new()
    }

    /// The named sub-agents the Fleet session's Claude Code agent may hand
    /// work to, as the JSON its `--agents` flag takes. `None`: none.
    fn fleet_subagents(&self) -> Option<String> {
        None
    }

    /// What a dispatched task's target is given: `task`, with whatever the
    /// caller's request, its team (`team`, the other tasks given out with
    /// this one) and the report it owes add. Also says which mission the
    /// task belongs to, which the caller then expects it in
    /// ([`expect_task`](Self::expect_task)).
    fn brief_task(
        &self,
        _caller: &Session,
        _target: &Session,
        task: &str,
        _team: &[TeamMember],
        _mission: Option<MissionId>,
    ) -> BriefedTask {
        BriefedTask {
            given: task.to_string(),
            mission: None,
        }
    }

    // ── The requests a session works on (missions) ─────────────────────

    /// The session runtime, which a mission's reports are sent through as a
    /// turn of the caller's own.
    fn use_runtime(&self, _rt: &Arc<Supervisor>) {}

    /// A send exchange on `session` begins. `question` is the user's message
    /// it answers, and `starts_request` whether the send is a message of the
    /// user's (not one of the app's own turns). `Some` when the send hands
    /// the session the reports of the tasks it gave out: the exchange shows
    /// it as one line and answers the request they served.
    fn exchange_begins(
        &self,
        _session: &Session,
        _text: &str,
        _command_id: &str,
        _question: &str,
        _starts_request: bool,
    ) -> Option<ResultsTurn> {
        None
    }

    /// The send exchange on `session_id` has ended.
    fn exchange_ends(&self, _session_id: &str) {}

    /// The user interrupted the turn of `session_id`.
    fn turn_interrupted(&self, _session_id: &str) {}

    /// `caller` gave out `given` (the briefed text) for `mission`.
    fn expect_task(&self, _caller: &str, _given: &str, _mission: MissionId) {}

    /// `caller` takes back `given`, which never started.
    fn unexpect_task(&self, _caller: &str, _given: &str) {}

    /// The run of a task `caller` gave `target` starts.
    fn task_started(&self, _caller: &str, _target: &Session, _given: &str, _task_for_card: &str) {}

    /// The run `caller` gave `target_id` succeeded with the report `text`.
    fn task_reported(&self, _caller: &str, _target_id: &str, _text: &str) {}

    /// The run `caller` gave `target_id` ended (its result card is stored).
    fn task_finished(&self, _caller: &str, _target_id: &str, _success: bool, _summary: &str) {}

    // ── After a Fleet turn ─────────────────────────────────────────────

    /// The Fleet session's turn ended with `content`, before it is stored:
    /// carry out what the answer asks for and clean the answer's text.
    /// `Some` asks for a follow-up turn of the same exchange, while
    /// `follow_ups_left` is above zero.
    async fn fleet_turn_ended(
        &self,
        _st: &AppState,
        _emitter: &Emitter,
        _session: &Session,
        _content: &mut [Value],
        _follow_ups_left: u32,
    ) -> Option<FollowUp> {
        None
    }

    /// Whether the Fleet answer `text` asks for a follow-up turn, so its
    /// last events tell the renderer the exchange goes on.
    fn asks_follow_up(&self, _text: &str) -> bool {
        false
    }

    /// The input of the follow-up turn that answers the user's `question`
    /// with what `follow_up` gathered. `last`: no further one follows.
    fn follow_up_text(&self, question: &str, _follow_up: &FollowUp, _last: bool) -> String {
        question.to_string()
    }

    // ── Memory ─────────────────────────────────────────────────────────

    /// A turn of `session` ended and the session is idle: what it leaves
    /// for memory is scheduled, in the background.
    fn session_idle(&self, _pool: &SqlitePool, _session: &Session) {}

    /// Context from earlier work to put before the user's `text`, if any.
    async fn recall_context(
        &self,
        _pool: &SqlitePool,
        _text: &str,
        _session_id: &str,
        _project_path: Option<&str>,
        _user_id: Option<&str>,
    ) -> Option<String> {
        None
    }

    // ── Routing ────────────────────────────────────────────────────────

    /// The decision router that is always there, the fallback of every
    /// other one.
    fn fallback_router(&self) -> Arc<dyn DecisionRouter> {
        Arc::new(PassthroughRouter)
    }

    /// Which agent and model an Auto session's turn of `text` runs on.
    async fn route_auto_turn(
        &self,
        _st: &AppState,
        _session_id: &str,
        _text: &str,
    ) -> RoutingResolution {
        RoutingResolution {
            agent: AgentKind::Claude,
            model: String::new(),
            decision_id: None,
            freshly_routed: false,
            base_url_override: None,
            extra_headers: http::HeaderMap::new(),
            tool_override: Some(DEFAULT_TOOL.to_string()),
        }
    }

    /// The agent a new session gets when nothing named one.
    async fn pick_spawn_tool(&self, _st: &AppState) -> String {
        DEFAULT_TOOL.to_string()
    }

    // ── Free features ──────────────────────────────────────────────────

    /// The user's draft `text`, rewritten. `None`: left as it is.
    async fn enhance_prompt(
        &self,
        _pool: &SqlitePool,
        _session_id: &str,
        _text: &str,
    ) -> Option<EnhancedPrompt> {
        None
    }

    /// An Enhance's `draft` as the agent gets it, when the agent rewrites
    /// the draft itself. As it is when the build has no prompt enhancer.
    fn rewrite_turn(&self, draft: &str) -> String {
        draft.to_owned()
    }

    /// The personas a new agent may start as.
    fn personas(&self) -> &'static [Persona] {
        &[]
    }

    /// The new-agent dialog's ready-made roles, as the renderer shows them
    /// (no prompt text). An empty list when the build has none.
    fn persona_cards(&self) -> Value {
        Value::Array(Vec::new())
    }

    /// The text a message to Fleet gives its agent, composed from what the
    /// renderer sends beside it (`fleet_turn`, read with [`FleetTurn`]: the
    /// hub's mode, the sessions Fleet may use, and those open in another app
    /// right now, which Fleet may know about and never use). `None`: the
    /// message goes as it was typed.
    fn fleet_turn_text(&self, _message: &str, _fleet_turn: &Value) -> Option<String> {
        None
    }

    /// Whether `tool` is one of the studio's (image or video) tools.
    fn is_studio_tool(&self, _tool: &str) -> bool {
        false
    }

    // ── Agents giving each other work ──────────────────────────────────

    /// Whether `caller`'s agent may start a new agent.
    fn authorize_spawn(&self, _caller: &Session) -> Result<(), String> {
        Ok(())
    }

    /// Whether the agent of session `caller_id` may give another agent work.
    fn authorize_dispatch(&self, _caller_id: &str) -> Result<(), String> {
        Ok(())
    }
}

fn cell() -> &'static RwLock<Option<Arc<dyn FleetIntelligence>>> {
    static CELL: RwLock<Option<Arc<dyn FleetIntelligence>>> = RwLock::new(None);
    &CELL
}

/// Make `intelligence` the process's, for the code that has no `AppState`.
/// The backend's start does it with the one it was given.
pub fn install(intelligence: Arc<dyn FleetIntelligence>) {
    *cell().write().unwrap_or_else(|p| p.into_inner()) = Some(intelligence);
}

/// The process's intelligence: the one installed, else the default.
pub fn installed() -> Arc<dyn FleetIntelligence> {
    if let Some(i) = cell().read().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return Arc::clone(i);
    }
    default()
}

/// The intelligence a backend gets when its starter names none: the basic
/// one.
pub fn default() -> Arc<dyn FleetIntelligence> {
    Arc::new(BasicIntelligence)
}
