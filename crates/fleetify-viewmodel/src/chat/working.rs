//! The line under an answer that is being written: what the agent does, for how
//! long, and what it thinks (`message/streaming-message.tsx`). A chat's composer
//! says that itself, so the line is only where there is none.

use fleetify_content::directives::count_spawns;

use super::message::Block;
use super::transcript::Transcript;
use super::turns::Reads;
use crate::js;
use crate::steps::{duration, live, Names};

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "WorkingLine")
)]
pub struct Working {
    /// "Reading page.tsx".
    pub says: String,
    /// "3 steps", where they don't show themselves.
    pub steps: Option<String>,
    /// When the turn started, in Unix milliseconds.
    pub since: Option<i64>,
    /// What it thinks.
    pub thinks: Option<String>,
}

impl Working {
    /// Nothing while no turn runs.
    pub fn of(chat: &Transcript, reads: Reads, names: Names<'_>) -> Option<Self> {
        if !chat.turn.running {
            return None;
        }
        let shows_all = !reads.is_summary();
        let is_done = |id: &str| {
            let mut calls = chat.answer.iter();
            calls.any(|block| matches!(&**block, Block::ToolUse { tool_id, .. } if tool_id == id))
        };
        let running = || chat.calls.iter().filter(|(id, _)| !is_done(id));
        let last = running().next_back().filter(|_| shows_all);
        let thinks = Some(&**chat.thinking).filter(|text| shows_all && !text.is_empty());
        let written: String = chat
            .answer
            .iter()
            .filter_map(|block| block.text())
            .collect();
        let says = match (last, count_spawns(&written)) {
            (Some((_, call)), _) => live(&call.name, &call.input, names),
            (None, 1) => "creating agent".to_owned(),
            (None, count @ 2..) => format!("creating {count} agents"),
            (None, _) if thinks.is_some() || chat.answer.is_empty() => "thinking".to_owned(),
            (None, _) => "writing".to_owned(),
        };
        let calls = chat.answer.iter();
        let calls = calls.filter(|block| matches!(***block, Block::ToolUse { .. }));
        let count = calls.count() + if shows_all { running().count() } else { 0 };
        let steps = match count {
            0 => None,
            1 => Some("1 step".to_owned()),
            _ => Some(format!("{count} steps")),
        };
        Some(Self {
            says: js::capitalised(&says),
            steps: steps.filter(|_| reads.folds()),
            since: chat.turn.since,
            thinks: thinks
                .filter(|text| !js::trim(text).is_empty())
                .map(str::to_owned),
        })
    }
}

/// For how long something goes on that started at `since`. Nothing in its first
/// second.
pub fn so_far(since: i64, now: i64) -> Option<String> {
    let passed = now - since;
    (passed >= 1000).then(|| duration(passed / 1000 * 1000))
}
