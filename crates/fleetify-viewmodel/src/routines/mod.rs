//! Routines: tasks that agents do again and again
//! (`services/routines-runtime.ts`, `components/workflows/WorkflowsPage.tsx`).

pub mod activity;
mod book;
pub mod facts;
pub mod form;
pub mod labels;
mod schedule;
pub mod templates;
pub mod time_field;

use serde::{Deserialize, Serialize};

pub use book::Book;
pub use schedule::{next_run, upcoming, Zone};

/// When a routine runs by itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Schedule {
    /// Never: only when the user says so.
    Manual,
    Hourly,
    #[default]
    Daily,
    Weekdays,
    /// On the weekday it was made on.
    Weekly,
}

impl Schedule {
    pub const ALL: [Self; 5] = [
        Self::Manual,
        Self::Hourly,
        Self::Daily,
        Self::Weekdays,
        Self::Weekly,
    ];

    /// Whether it runs at a time of the day that the user picks.
    pub fn has_time(self) -> bool {
        matches!(self, Self::Daily | Self::Weekdays | Self::Weekly)
    }
}

/// Which session a routine works in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// One of its own, which its later runs go on with.
    #[default]
    New,
    /// One of the user's.
    Resume,
}

/// A task that an agent does again and again. Times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub target: Target,
    pub permission_mode: String,
    /// The folder its own session works in.
    pub project_path: String,
    /// The agent of its own session.
    pub provider: String,
    pub model_id: String,
    pub effort: Option<String>,
    pub use_worktree: bool,
    /// The ready-made agent its own session starts as.
    pub agent_template: Option<String>,
    /// The user's session it works in.
    pub resume_session_id: Option<String>,
    pub schedule: Schedule,
    /// The time of the day, "09:00".
    pub schedule_time: String,
    pub created_at: i64,
    /// Whether it runs by itself. The user can pause that.
    pub is_enabled: bool,
    /// Its own session, once a run has made it.
    pub rolling_session_id: Option<String>,
    /// The instructions that session got last. When the user changes them, its
    /// agent is told what is different.
    pub last_sent: Option<String>,
    /// When its last run began, whatever became of that run in the log.
    pub last_run: Option<i64>,
}

impl Default for Routine {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            instructions: String::new(),
            target: Target::New,
            permission_mode: "default".to_owned(),
            project_path: String::new(),
            provider: "claude-code".to_owned(),
            model_id: "claude-sonnet-4-6".to_owned(),
            effort: Some("high".to_owned()),
            use_worktree: true,
            agent_template: None,
            resume_session_id: None,
            schedule: Schedule::Daily,
            schedule_time: "09:00".to_owned(),
            created_at: 0,
            is_enabled: true,
            rolling_session_id: None,
            last_sent: None,
            last_run: None,
        }
    }
}

impl Routine {
    /// What its agent is told on the next run.
    pub fn prompt(&self) -> String {
        let new = &self.instructions;
        match &self.last_sent {
            Some(before) if before != new => format!(
                "The routine's instructions have been updated. Review your previous work and \
                 apply the changes below.\n\n\
                 ─── Previous instructions ───\n{}\n\n\
                 ─── New instructions ───\n{}\n\n\
                 Please update what you set up before so it matches the new instructions.",
                before.trim(),
                new.trim()
            ),
            _ => new.clone(),
        }
    }

    /// Whether `other` can go on in this one's session: a session keeps its
    /// folder and the agent it was made with. Its model, its effort and what it
    /// may do unasked can be changed.
    pub fn shares_session(&self, other: &Self) -> bool {
        self.target == other.target
            && match self.target {
                Target::Resume => self.resume_session_id == other.resume_session_id,
                Target::New => {
                    self.project_path == other.project_path
                        && self.provider == other.provider
                        && self.use_worktree == other.use_worktree
                        && self.agent_template == other.agent_template
                }
            }
    }

    /// Takes over what the user changed in the form. What the runs keep stays,
    /// unless it now needs another session.
    pub fn take_edits(&mut self, edited: Self) {
        let moved = !self.shares_session(&edited);
        *self = Self {
            id: std::mem::take(&mut self.id),
            created_at: self.created_at,
            is_enabled: self.is_enabled,
            rolling_session_id: self.rolling_session_id.take().filter(|_| !moved),
            last_sent: self.last_sent.take().filter(|_| !moved),
            last_run: self.last_run,
            ..edited
        };
    }
}

/// How a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Ok,
    Error,
}

/// One time a routine ran. Times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub routine_id: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: Status,
    pub session_id: Option<String>,
    /// Whether its agent waits for the user: for a permission or an answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_user: bool,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What its agent said last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
}

impl Run {
    pub fn is_running(&self) -> bool {
        self.status == Status::Running
    }

    /// How long it took, once it is over.
    pub fn took(&self) -> Option<i64> {
        self.finished_at.map(|at| at - self.started_at)
    }

    /// "Running", "Needs you", "Completed", or why it failed.
    pub fn status_label(&self) -> &str {
        match self.status {
            Status::Running if self.needs_user => "Needs you",
            Status::Running => "Running",
            Status::Ok => "Completed",
            Status::Error => self.error.as_deref().unwrap_or("Failed"),
        }
    }
}

/// The last message of a run's agent, in short.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Outcome {
    pub text: String,
    /// How many tools it used.
    pub tools: usize,
    pub has_thought: bool,
}
