//! What goes over the wire, as the backend writes and reads it. No I/O.
//!
//! The backend has its own types; these are the client's. Fields a newer
//! backend adds are ignored, and a frame of a type not listed here arrives as
//! [`Event::Other`].

mod agents;
mod chat;
mod command;
mod docker;
mod frames;
mod ledger;
mod library;
mod mcp;
mod metrics;
mod planning;
mod plugins;
mod providers;
mod remote;
mod session;
mod settings;
mod usage;

pub use agents::{
    AgentItem, AgentTemplate, CatalogCheck, ClaudeFile, Effort, Features, FolderEntry, FoundFile,
    GitState, ListedModel, ListedModels, Persona, PluginCommand, SavedPrompt, TextHit,
};
pub(crate) use chat::readable;
pub use chat::{
    AgentModel, Artifact, AttachedServer, Attachment, Compacted, DispatchPhase, DispatchResult,
    DispatchStream, DispatchStreamKind, ExternalOpen, LoginKind, PermissionPrompt, Question,
    QuestionOption, QuestionPrompt, RemoteRefusal, SideAnswered, SideEvent, SlashCommand,
    SpawnDraft, SpawnForm, SpawnGap, SpawnStatus,
};
pub use command::{
    Answer, Command, CommandFrame, FleetTurn, RosterSession, Send, SentImage, SessionElsewhere,
    CONTROL_TTL_MS, SEND_TTL_MS,
};
pub(crate) use docker::{AgentInside, DockerContainers, DockerImages};
pub use docker::{
    ComposeFile, ContainerFolder, ContainerRecipe, ContainerSource, DockerContainer, DockerImage,
    DockerStatus,
};
pub use frames::{
    now_ms, Attach, Event, Frame, LogPos, RejectReason, RuntimeState, StreamFrame, TextDelta, Turn,
};
pub(crate) use ledger::FleetAnswer;
pub use ledger::{
    Activity, AgentMemory, FleetSnapshot, FleetSnapshotSession, InstructionFile, LastDeed,
    MemoryFile, MemoryItem, NamedRouter, ProjectNote, RoutingDecision, RoutingSummary,
    RoutingTotals, SessionDetail, Todo, UserMemory,
};
pub use library::{
    HandlerFile, HookDraft, HookMode, HookSpec, LibraryDraft, LibraryItem, LibraryKind,
    LibraryScope, RuleDraft, RuleFormat, RuleSpec,
};
pub(crate) use mcp::Attempted;
pub use mcp::{McpBundle, McpProbe, McpServer, McpStatus, McpTool};
pub use metrics::{
    LiveTurn, Metrics, Outcomes, Pace, PaceBasis, Rate, RecentTurn, SessionMetrics, Spread,
    TokenCount, TurnGroup, TurnSummary,
};
pub use planning::{BatchDispatch, Dispatch, FleetBatch, FleetPlan};
pub use plugins::{
    CatalogPlugin, Declares, PluginAuthor, PluginBackup, PluginChange, PluginDetail, PluginDone,
    PluginExcess, PluginInstall, PluginInventory, PluginManifest, PluginOrder, PluginReview,
    PluginScope, PluginScopeKind, PluginSecret, PluginServer, PluginShown, PluginSource,
    ProviderDeclares,
};
pub(crate) use plugins::{PluginConflict, PluginSecrets};
pub use providers::{
    Account, AccountKind, AgentSignIn, Deleted, FoundOllama, FoundProviders, KeyCheck, KeyProvider,
    Modalities, OllamaModel, ScannedAgent, TokenCheck,
};
pub(crate) use providers::{
    AccountInUse, Accounts, KeyChecks, NewAccount, OllamaModels, RoutingModels,
};
pub use remote::{
    ConfigHost, EntryKind, OldServer, OldServersTaken, Platform, Probe, ProbeOf, ProbedAgent,
    PromptAnswer, Server, ServerEntry, ServerEvent, ServerFailure, ServerFolder, ServerMode,
    ServerPlace, ServerPolicy, ServerRemoved, ServerSetup, ServerState, ServerTest, SessionRef,
    SshPrompt, SshPromptKind, StateOf, ToAttach, WindowsProbe,
};
pub(crate) use remote::{ServerInUse, ServerStands, TestAnswer};
pub use session::{
    is_display_only, AgentMessage, Cloned, GitDiff, KeptConversation, Message, NewPlace,
    NewSession, NextRound, RemoteBranches, RunsAt, Session, SessionChange, StatusChange, Stopped,
    TaskOutput,
};
pub use settings::{AgentMode, ElsewhereQuestion, ElsewhereSwitch};
pub(crate) use settings::{ElsewhereSwitches, KeptAgentMode, Rules, Switched};
pub(crate) use usage::AgentAccounts;
pub use usage::{
    AccountPlan, AgentAccount, AgentSetup, Billing, ModelTokens, PlanWindow, RoutedTurn,
    SetupServer, TurnReport, WindowStatus,
};
