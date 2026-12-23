//! What goes over the wire, as the backend writes and reads it. No I/O.
//!
//! The backend has its own types; these are the client's. Fields a newer
//! backend adds are ignored, and a frame of a type not listed here arrives as
//! [`Event::Other`].

mod chat;
mod command;
mod frames;
mod session;

pub use chat::{
    AgentModel, Artifact, AttachedServer, Compacted, DispatchPhase, DispatchResult, DispatchStream,
    DispatchStreamKind, ExternalOpen, LoginKind, PermissionPrompt, Question, QuestionOption,
    QuestionPrompt, RemoteRefusal, SlashCommand, SpawnDraft, SpawnForm, SpawnGap, SpawnStatus,
};
pub use command::{
    Answer, Command, CommandFrame, FleetTurn, RosterSession, Send, SentImage, SessionElsewhere,
    CONTROL_TTL_MS, SEND_TTL_MS,
};
pub use frames::{
    now_ms, Attach, Event, Frame, LogPos, RejectReason, RuntimeState, StreamFrame, TextDelta, Turn,
};
pub use session::{
    is_display_only, AgentMessage, Message, NewSession, Session, SessionChange, StatusChange,
    Stopped,
};
