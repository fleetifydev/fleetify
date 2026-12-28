//! A session's chat.

pub mod about;
pub mod agent_sign_in;
pub mod asking;
mod board;
pub mod branches;
pub mod brands;
mod cards;
pub mod composer;
mod connection;
mod context;
pub mod details;
pub mod dictation;
pub mod element;
pub mod export;
mod fleet;
pub mod given;
mod glance;
mod history;
pub mod introduction;
pub mod limits;
mod live;
mod message;
pub mod notes;
pub mod notices;
pub mod orders;
pub mod outline;
#[cfg(test)]
mod parity;
mod programs;
mod prompts;
pub mod pulls;
pub mod reading;
pub mod saved_prompts;
mod send;
pub mod spawn;
mod state;
mod transcript;
mod turn;
pub mod turns;
mod vm;
pub mod working;

pub use context::EnhanceError;
pub use live::{Live, LiveKind, LiveTone};
pub use message::{
    Attachment, Block, CliLogin, Decision, Image, Message, Page, PageKind, RefusalCard,
    ReportLevel, Role,
};
pub use send::Outgoing;
pub use transcript::{
    AgentModels, Compaction, CompactionState, Container, Dispatch, Draft, History,
    PermissionRequest, QuestionRequest, Step, StepStatus, Subagent, SubagentStatus, SubagentUsage,
    ToolCall, Transcript, TranscriptChange, Turn,
};
pub use vm::{ChatTranscriptVm, ChatsVm, ClearError};
