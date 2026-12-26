//! What the page says of a routine and of its runs, beside their times.

use std::sync::Arc;

use fleetify_client::protocol::{Persona, Session};

use super::{Book, Outcome, Routine, Run, Status, Target};
use crate::agents::{models, modes, Lineup};

/// How many of its last runs a routine is judged by.
pub const LATEST: usize = 14;

/// The colours of a small sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Neutral,
    Blue,
    Purple,
    Orange,
    Yellow,
}

/// A small sign on a routine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub tint: Tint,
    pub says: String,
    /// It goes on right now.
    pub is_live: bool,
}

impl Chip {
    fn new(tint: Tint, says: impl Into<String>) -> Self {
        Self {
            tint,
            says: says.into(),
            is_live: false,
        }
    }
}

/// What a routine works with.
#[derive(Debug, Clone)]
pub struct Facts {
    pub agent: String,
    /// What people call its model.
    pub model: String,
    /// What it may do unasked.
    mode: Option<Chip>,
    /// The ready-made agent it starts as.
    pub persona: Option<String>,
    /// The user's session it works in, while that is there.
    pub session: Option<Arc<Session>>,
    pub folder: String,
}

impl Facts {
    /// `session` finds one by its ID.
    pub fn of(
        routine: &Routine,
        personas: &[Persona],
        lineup: &Lineup,
        session: impl Fn(&str) -> Option<Arc<Session>>,
    ) -> Self {
        let session = routine.resumes().and_then(session);
        // A session of the user's has its own agent, and its own folder.
        let folder = match (&session, routine.target) {
            (Some(session), _) => &*session.project_path,
            (None, Target::New) => &routine.project_path,
            (None, Target::Resume) => "",
        };
        let (agent, model, mode) = match &session {
            Some(session) => (
                &session.tool,
                session.model_name.as_deref(),
                &session.permission_mode,
            ),
            None => (
                &routine.provider,
                Some(&*routine.model_id),
                &routine.permission_mode,
            ),
        };
        let all = modes::permission_of(&lineup.agents, agent).modes();
        let mode = modes::current(&all, mode);
        let mode = mode.map(|mode| Chip::new(of_mode(&mode.id), &*mode.label));
        let persona = routine.agent_template.as_deref();
        let persona = persona.filter(|_| lineup.features.personas && session.is_none());
        let persona = persona.and_then(|id| personas.iter().find(|persona| persona.id == id));
        Self {
            model: models::label(&lineup.groups(agent, &[]), agent, model),
            agent: agent.clone(),
            mode,
            persona: persona.map(|persona| format!("{} {}", persona.icon, persona.name)),
            folder: folder.to_owned(),
            session,
        }
    }

    /// The signs on its routine.
    pub fn chips(&self, routine: &Routine, book: &Book) -> Vec<Chip> {
        let live = book.live_run(&routine.id).map(|run| Chip {
            is_live: !run.needs_user,
            ..Chip::new(run.tint(), run.status_label())
        });
        let paused = (!routine.is_enabled).then(|| Chip::new(Tint::Orange, "Paused"));
        let is_new = routine.target == Target::New;
        let works_in = if is_new {
            Chip::new(Tint::Blue, "New session")
        } else {
            Chip::new(Tint::Purple, "Resume session")
        };
        let worktree = (is_new && routine.use_worktree).then_some("Worktree");
        let persona = self.persona.as_deref();
        let rest = worktree.into_iter().chain(persona);
        live.into_iter()
            .chain(paused)
            .chain([works_in])
            .chain(self.mode.clone())
            .chain(rest.map(|says| Chip::new(Tint::Neutral, says)))
            .collect()
    }
}

/// Yellow for what lets an agent work unasked.
fn of_mode(mode: &str) -> Tint {
    match mode {
        "bypassPermissions" | "auto" => Tint::Yellow,
        "plan" => Tint::Blue,
        _ => Tint::Neutral,
    }
}

/// The sign for how a session stands.
pub fn of_session(status: &str) -> Chip {
    let tint = match status {
        "running" => Tint::Blue,
        "waiting" => Tint::Orange,
        "error" => Tint::Yellow,
        _ => Tint::Neutral,
    };
    Chip::new(tint, status)
}

impl Routine {
    /// The user's session it works in.
    pub fn resumes(&self) -> Option<&str> {
        let session = self.resume_session_id.as_deref();
        session.filter(|_| self.target == Target::Resume)
    }

    /// The agent it works with. Nobody knows that of a session that is gone.
    pub fn agent(&self, session: impl Fn(&str) -> Option<Arc<Session>>) -> Option<String> {
        match self.target {
            Target::New => Some(self.provider.clone()),
            Target::Resume => Some(session(self.resumes()?)?.tool.clone()),
        }
    }

    /// What it is there for, in one line.
    pub fn about(&self) -> Option<String> {
        let about = if self.description.is_empty() {
            &self.instructions
        } else {
            &self.description
        };
        let about: Vec<_> = about.split_whitespace().collect();
        (!about.is_empty()).then(|| about.join(" "))
    }
}

impl Run {
    pub fn tint(&self) -> Tint {
        match self.status {
            Status::Running if self.needs_user => Tint::Yellow,
            Status::Running => Tint::Blue,
            Status::Ok => Tint::Neutral,
            Status::Error => Tint::Orange,
        }
    }
}

/// How the last run of a routine stands, in short.
pub fn last_was(last: Option<&Run>) -> &'static str {
    match last.map(|run| (run.status, run.needs_user)) {
        None => "never",
        Some((Status::Running, true)) => "needs you",
        Some((Status::Running, false)) => "running",
        Some((Status::Ok, _)) => "ok",
        Some((Status::Error, _)) => "error",
    }
}

impl Outcome {
    /// "3 tool calls · reasoned". `None` without any.
    pub fn did(&self) -> Option<String> {
        let plural = if self.tools == 1 { "" } else { "s" };
        let thought = if self.has_thought { " · reasoned" } else { "" };
        (self.tools > 0).then(|| format!("{} tool call{plural}{thought}", self.tools))
    }
}
