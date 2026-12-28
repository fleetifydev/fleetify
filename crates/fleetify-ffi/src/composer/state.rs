//! What Swift sees of a composer.

use fleetify_viewmodel::agents::modes::{Lock as ModeLock, Tone};
use fleetify_viewmodel::agents::reach::{Sandbox, ToolRules};
use fleetify_viewmodel::chat::branches::Side;
use fleetify_viewmodel::chat::composer::{Does, Presence};
use fleetify_viewmodel::chat::dictation::Mic;
use fleetify_viewmodel::chat::limits::Limits;
use fleetify_viewmodel::chat::pulls::{Outcome, Standing};
use fleetify_viewmodel::help::Help;

use super::hub::ComposerOnMap;
use super::servers::ComposerServers;

/// A composer at one moment.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComposerState {
    /// What the field has to hold now, if the core changed that.
    pub written: Option<ComposerText>,
    /// What the window has to do now.
    pub effects: Vec<ComposerEffect>,
    pub presence: Presence,
    /// Where the session is open outside the app, and what it does there.
    pub elsewhere: Option<String>,
    /// What the empty field says.
    pub says: String,
    pub does: Does,
    /// A turn runs.
    pub is_running: bool,
    /// The agent waits for a yes or no, and the field takes nothing.
    pub is_locked: bool,
    /// The files mentioned in the text, each with its "@".
    pub marks: Vec<TextRange>,
    /// What goes with the message.
    pub files: Vec<ComposerFile>,
    /// The message that goes out when the turn that runs ends.
    pub queued: Option<QueuedMessage>,
    pub question: Option<ComposerQuestion>,
    pub permission: Option<ComposerPermission>,
    pub picking: Option<ComposerPicking>,
    pub enhanced: ComposerEnhanced,
    pub can_enhance: bool,
    pub dictation: ComposerDictation,
    /// The room in the chat and the windows of the agent's plan, once
    /// something is known of them.
    pub limits: Option<Limits>,
    pub can_compact: bool,
    /// The branches the session works on.
    pub place: Option<WorkPlace>,
    /// Another number has other choices (`Composer::choices`).
    pub choices_number: u64,
    /// What there is besides under Fleet's map.
    pub on_map: Option<ComposerOnMap>,
    /// The servers whose tools the agent gets, for who has any.
    pub servers: Option<ComposerServers>,
}

/// A text with a caret in it. Places are in UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerText {
    pub text: String,
    pub caret: usize,
}

/// A part of the field's text, in UTF-16 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TextRange {
    pub start: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ComposerEffect {
    /// A message went out: the chat goes to its end.
    Sent,
    /// What was said is in the field, where the user goes on.
    Heard,
    /// The user wants another session.
    NewSession,
    OpenRunPanel,
    /// What the app can do is to be listed.
    OpenHelp {
        help: Help,
    },
    /// The user picks one of the saved prompts (`Composer::prompts`).
    OpenPrompts,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerFile {
    pub number: u64,
    pub name: String,
    /// The same at length.
    pub about: String,
    pub kind: ComposerFileKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ComposerFileKind {
    File,
    Image,
    /// An element of a web page, whose name can be one from code.
    Element {
        is_code: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueuedMessage {
    pub text: String,
    /// The same on one line, or how many files it is.
    pub words: String,
}

/// A question of the agent's, one of several.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerQuestion {
    /// That of all of them.
    pub id: String,
    /// Which one it is, from 0, of how many.
    pub step: usize,
    pub count: usize,
    pub question: String,
    /// More than one option can be picked.
    pub many: bool,
    pub options: Vec<ComposerOption>,
    /// The field for the user's own words, if they may use them.
    pub own: Option<OwnAnswer>,
    /// There is something to go on with.
    pub is_answered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerOption {
    pub label: String,
    pub about: Option<String>,
    pub is_picked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OwnAnswer {
    pub text: String,
    /// What the empty field says.
    pub hint: String,
    /// It has room for more than one line.
    pub is_long: bool,
}

/// Whether the agent may do something.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerPermission {
    pub id: String,
    /// "Can I run a shell command?"
    pub question: String,
    pub tool: String,
    /// What it would do. Empty when the agent doesn't say.
    pub detail: String,
    /// How many lines that is.
    pub lines: usize,
    /// That is too long to show it all at first.
    pub is_long: bool,
    /// All that the tool was given, where the detail leaves some of it out.
    pub input: Option<String>,
    pub can_always_allow: bool,
}

/// What is picked from while typing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerPicking {
    /// The row that Enter picks.
    pub on: usize,
    /// What was typed of the word.
    pub typed: String,
    pub rows: PickingRows,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PickingRows {
    Commands {
        commands: Vec<CommandRow>,
    },
    Files {
        files: Vec<FileRow>,
        /// More may come.
        is_searching: bool,
    },
    /// The agents to mention to Fleet, and then the folders they work in.
    Agents {
        agents: Vec<MentionRow>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CommandRow {
    /// With its slash.
    pub name: String,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileRow {
    pub name: String,
    /// The folder it is in, from the session's. Empty for that one.
    pub folder: String,
    pub is_folder: bool,
}

/// An agent to mention, or a folder.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MentionRow {
    pub name: String,
    /// What stands beside the name: a folder, or how the agent is.
    pub about: String,
    /// That is a folder.
    pub has_folder: bool,
    /// How the agent is: running, waiting, starting or idle. `None` for a
    /// folder.
    pub status: Option<String>,
}

/// What became of the draft that was to be written better.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ComposerEnhanced {
    No,
    Underway,
    /// What to say about it.
    Says {
        says: String,
    },
    /// It is in the field, and the one before can come back.
    Done,
}

/// Writing by voice.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerDictation {
    /// The button while it has to do with dictation. Without one it does what
    /// `ComposerState::does` says.
    pub mic: Option<MicButton>,
    /// Why the last one didn't work, for a while.
    pub failed: Option<String>,
    /// The microphones there are, once they were looked for.
    pub microphones: Vec<Microphone>,
    /// The `id` of the one that was picked. Without one it is the system's own.
    pub microphone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MicButton {
    pub does: Mic,
    pub name: String,
    /// What it says of itself.
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Microphone {
    pub id: String,
    pub name: String,
    /// The system's own.
    pub is_default: bool,
}

/// Where a session works.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WorkPlace {
    /// Its own branch, if it has one, and the repository's.
    pub own: Option<WorkBranch>,
    pub base: WorkBranch,
    /// It works in a worktree.
    pub is_worktree: bool,
    /// The branches can be pressed for their menus.
    pub has_menus: bool,
    pub counts: Option<WorkCounts>,
    pub sync: Option<SyncButton>,
    /// The one that is open.
    pub menu: Option<WorkBranchMenu>,
    pub pulls: WorkPulls,
}

/// What shows of the repository's pull requests.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WorkPulls {
    /// The one that is picked, before the branches, and all that are open.
    pub chip: Option<PullChip>,
    pub rows: Vec<PullRow>,
    /// It isn't known yet if the branch has one.
    pub is_checking: bool,
    /// What can be done with the one that shows.
    pub cluster: Option<PullCluster>,
    /// The branch's own, once it was merged.
    pub merged: Option<MergedPull>,
    /// The branch's own, once it was closed, if there is no other.
    pub closed: Option<u64>,
    /// One can be made for the branch.
    pub making: Option<MakingPull>,
    /// Who would review what the branch changes, if there is something.
    pub reviewer: Option<String>,
}

/// What making a pull request does.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MakingPull {
    pub button: PullButton,
    pub branches: String,
    /// The user can write it, or make a draft.
    pub has_more: bool,
    pub says: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullChip {
    pub number: u64,
    pub standing: Standing,
    pub word: String,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullRow {
    pub number: u64,
    pub name: String,
    pub is_draft: bool,
    pub standing: Standing,
    pub is_shown: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PullCluster {
    pub number: u64,
    /// `None` for one without any.
    pub checks: Option<PullChecks>,
    pub button: PullButton,
    /// The agent is to resolve its conflicts before it is merged.
    pub resolves: bool,
    /// What the user is asked before.
    pub asking: Option<MergeAsking>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PullChecks {
    pub passed: usize,
    pub failed: usize,
    pub running: usize,
    /// The part of them that is done.
    pub done: f32,
    pub title: String,
    pub all: Vec<PullCheck>,
    /// The page with them.
    pub page: Option<String>,
    /// Some that failed can run again.
    pub can_run_again: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullCheck {
    pub name: String,
    pub outcome: Outcome,
    pub url: Option<String>,
    pub can_run_again: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullButton {
    pub says: String,
    pub hint: String,
    pub is_busy: bool,
    pub can_press: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MergeAsking {
    pub title: String,
    pub name: String,
    pub branches: String,
    pub says: String,
    pub agrees: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MergedPull {
    pub number: u64,
    /// In a worktree, for what comes next.
    pub starts: Option<PullButton>,
}

/// How many lines the branch adds, and how many it takes away.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkCounts {
    pub added: Option<String>,
    pub removed: Option<String>,
    pub hint: String,
}

/// The button that brings the base up to its remote.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncButton {
    pub says: String,
    pub hint: String,
    pub is_running: bool,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkBranchMenu {
    pub side: Side,
    pub title: String,
    /// `None` until git said them.
    pub rows: Option<Vec<WorkBranchRow>>,
    /// What it says without any.
    pub empty: String,
    /// Why what was picked didn't work.
    pub trouble: Option<String>,
    /// Why no other can be checked out now.
    pub waits: Option<String>,
    /// Something is being done, and nothing else can be.
    pub is_busy: bool,
    pub is_creating: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkBranchRow {
    pub name: String,
    /// The others come from it.
    pub is_base: bool,
    pub is_current: bool,
    /// It is being checked out.
    pub is_coming: bool,
    /// The open pull request that is from it.
    pub pull: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkBranch {
    pub name: String,
    /// The name, cut in its middle if it is long.
    pub short: String,
    /// It isn't there yet, or is only taken to be.
    pub is_faint: bool,
}

/// What the last turn ran with on "Auto".
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComposerRouted {
    pub agent: String,
    /// What it is, as a sentence.
    pub title: String,
}

/// What a session's agent runs with, and what else it could.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComposerChoices {
    /// The name of the model.
    pub model: String,
    pub effort: String,
    /// The effort that the user picked. On "Auto" the last turn may have got
    /// another.
    pub picked_effort: String,
    /// What the last turn ran with, on "Auto".
    pub routed: Option<ComposerRouted>,
    /// The mode, for an agent with more than one.
    pub mode: Option<ModeChoice>,
    /// The models, by the agent or provider they are picked in.
    pub groups: Vec<ModelGroup>,
    /// The group that the session's model is in.
    pub group: Option<String>,
    pub modes: Vec<ModeChoice>,
    /// What is said under the modes.
    pub modes_note: String,
    /// What the agent's commands can reach, and the rules for its tools, for one
    /// that can be told that.
    pub sandbox: Option<Sandbox>,
    pub tool_rules: Option<ToolRules>,
    pub efforts: Vec<EffortChoice>,
    /// Drafts can be written better in this build.
    pub has_enhancer: bool,
    /// The session runs in a terminal too.
    pub is_linked: bool,
    /// There are files to mention.
    pub has_folder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelGroup {
    pub id: String,
    pub label: String,
    /// The agent that runs its models.
    pub agent: String,
    /// It picks the model itself, and this says how.
    pub picks_itself: Option<String>,
    /// Why it can't be used.
    pub lock: Option<String>,
    pub models: Vec<ModelChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    /// How much a chat with it can hold: "200k".
    pub window: Option<String>,
    pub is_on: bool,
    /// Why it can't be picked.
    pub lock: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModeChoice {
    pub id: String,
    pub label: String,
    /// The mode in a word.
    pub word: String,
    /// As `word`, but no more than one of a mode the app doesn't know.
    pub short: String,
    pub tone: Tone,
    pub is_on: bool,
    /// Why it can't be picked.
    pub lock: Option<ModeLock>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EffortChoice {
    pub id: String,
    pub label: String,
    pub is_on: bool,
}
