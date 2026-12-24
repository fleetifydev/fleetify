//! A session's chat.

mod board;
mod cards;
mod connection;
mod context;
mod fleet;
mod glance;
mod history;
mod message;
pub mod notes;
#[cfg(test)]
mod parity;
mod prompts;
mod send;
mod state;
mod transcript;
mod turn;
mod vm;

pub use context::EnhanceError;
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
