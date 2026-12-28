//! Work given to other sessions, as the transcript shows it
//! (`message/dispatch-cards.tsx`, `message/dispatch-result-card.tsx`).

use fleetify_client::protocol::DispatchPhase;

use super::message::ReportLevel;
use super::transcript::Dispatch;
use crate::js;

/// How much of the task stands beside the session's name.
const TASK: usize = 70;
/// How much shows of what the session wrote or thought last.
const WRITTEN: usize = 280;
const THOUGHT: usize = 160;

/// What a session given work does right now.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "GivenDoing"))]
pub enum Doing {
    /// The end of what it wrote.
    Writes { text: String },
    /// The tool that it used last.
    Uses { tool: String },
    /// The end of what it thought.
    Thinks { text: String },
}

/// How far the work is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "GivenProgress")
)]
pub struct Progress {
    /// Said beside the task until something comes of it.
    pub stage: Option<String>,
    /// More about that.
    pub about: Option<String>,
    pub doing: Option<Doing>,
}

impl Progress {
    pub fn of(now: &Dispatch) -> Self {
        let stage = match now.phase {
            Some(DispatchPhase::Starting) if now.auto_woken => Some("Waking"),
            Some(DispatchPhase::Starting) => Some("Starting"),
            Some(DispatchPhase::Received) => Some("Received"),
            Some(DispatchPhase::Running) | None => None,
        };
        let about = "Agent was stopped — auto-waking it for this dispatch";
        let tool = now.last_tool.as_deref().filter(|tool| !tool.is_empty());
        let (wrote, thought) = (js::trim(&now.text), js::trim(&now.thinking));
        let doing = if !wrote.is_empty() {
            let text = js::tail(wrote, WRITTEN).to_owned();
            Some(Doing::Writes { text })
        } else if let Some(tool) = tool {
            Some(Doing::Uses {
                tool: tool.to_owned(),
            })
        } else if !thought.is_empty() {
            let text = js::tail(thought, THOUGHT).to_owned();
            Some(Doing::Thinks { text })
        } else {
            None
        };
        Self {
            stage: stage.map(str::to_owned),
            about: now.auto_woken.then(|| about.to_owned()),
            doing,
        }
    }
}

/// The start of `task`, for beside the session's name.
pub fn short_task(task: &str) -> Option<String> {
    if js::len(task) > TASK {
        return Some(format!("{}…", js::head(task, TASK)));
    }
    (!task.is_empty()).then(|| task.to_owned())
}

/// What the mark on a report says.
pub fn level_name(level: ReportLevel) -> &'static str {
    match level {
        ReportLevel::Info => "INFO",
        ReportLevel::Warn => "WARN",
        ReportLevel::Error => "ERROR",
    }
}
