//! The user's servers: what is saved of each, where its connection stands, and
//! what ssh asks.

use serde::{Deserialize, Serialize};

/// What a session on a server does unless the user says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerMode {
    /// Its agent runs there.
    Run,
    /// Its agent runs here, with the server's tools.
    Attach,
}

/// How freely agents run commands on a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerPolicy {
    ReadOnly,
    Ask,
    Full,
}

/// What the user says about a server. It has either an `ssh_alias`, a `Host`
/// of `~/.ssh/config`, or a `host`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSetup {
    pub name: String,
    pub ssh_alias: Option<String>,
    pub host: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// The folder new sessions start in.
    pub default_path: Option<String>,
    pub default_mode: ServerMode,
    pub policy: ServerPolicy,
    pub forward_api_keys: bool,
}

/// A server as Fleetify 0.4.0 kept it itself, before the backend did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldServer {
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// What the user called it.
    pub label: Option<String>,
}

/// What became of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct OldServersTaken {
    pub imported: usize,
    /// Those that are saved already, or that ssh couldn't use.
    pub skipped: usize,
}

/// A saved server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Server {
    pub id: String,
    #[serde(flatten)]
    pub setup: ServerSetup,
    pub state: ServerState,
    /// What was last found there.
    pub probe: Option<Probe>,
}

/// Where the connection to a server stands.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerState {
    Disconnected,
    Connecting,
    /// ssh waits for the answer to a prompt.
    NeedsYou {
        prompt_id: String,
    },
    Connected {
        /// None until it was measured.
        latency_ms: Option<u32>,
    },
    Error {
        #[serde(flatten)]
        why: ServerFailure,
        /// The backend tries again shortly by itself.
        #[serde(default)]
        retrying: bool,
    },
}

/// What the backend answers when it connected to a server.
#[derive(Debug, Deserialize)]
pub(crate) struct ServerStands {
    pub state: ServerState,
}

/// What to look into on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerPlace {
    /// The folder that the user set for it, else its home.
    Usual,
    /// A folder, by its whole path.
    Folder(String),
    /// The drives of a Windows server.
    Drives,
}

/// A folder on a server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ServerFolder {
    /// Its whole path. Empty for the list of a Windows server's drives.
    pub path: String,
    pub entries: Vec<ServerEntry>,
    #[serde(default)]
    pub platform: Platform,
}

/// Whose paths a server has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    #[default]
    Posix,
    Windows,
}

/// Something in a folder on a server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServerEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    File,
}

/// A server whose tools a session's agent gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToAttach {
    pub connection_id: String,
    /// The folder there that its tools start in. Without it, the usual one.
    pub workdir: Option<String>,
}

/// Why something with a server failed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServerFailure {
    /// For the user.
    pub message: String,
    /// The end of what ssh wrote.
    #[serde(default)]
    pub detail: String,
}

/// What was found on a server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Probe {
    #[serde(default)]
    pub platform: Platform,
    /// Its shell says something as it starts, which gets into what is read.
    #[serde(default)]
    pub login_noise: bool,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
    /// The user's home folder there.
    #[serde(default)]
    pub home: String,
    #[serde(default)]
    pub agents: Vec<ProbedAgent>,
    /// What only a Windows server says.
    #[serde(default)]
    pub windows: Option<WindowsProbe>,
}

/// An agent on a server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProbedAgent {
    pub provider_id: String,
    pub binary: String,
    /// None when it isn't installed.
    pub path: Option<String>,
    /// None when it can't tell.
    pub signed_in: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WindowsProbe {
    /// Whether PowerShell isn't held to its Constrained Language mode.
    pub full_language: bool,
    pub git: Option<String>,
}

/// What became of trying a server out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerTest {
    Reached(Probe),
    Failed(ServerFailure),
}

/// The answer to it.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum TestAnswer {
    Reached { probe: Probe },
    Failed { error: ServerFailure },
}

impl From<TestAnswer> for ServerTest {
    fn from(answer: TestAnswer) -> Self {
        match answer {
            TestAnswer::Reached { probe } => Self::Reached(probe),
            TestAnswer::Failed { error } => Self::Failed(error),
        }
    }
}

/// A session that uses a server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SessionRef {
    pub id: String,
    pub title: String,
}

/// What became of a server that was to be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerRemoved {
    Gone,
    /// It is still there: these sessions use it.
    InUse(Vec<SessionRef>),
}

/// The body of a refused removal.
#[derive(Deserialize)]
pub(crate) struct ServerInUse {
    pub error: String,
    #[serde(default)]
    pub sessions: Vec<SessionRef>,
}

/// A `Host` of the user's `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ConfigHost {
    pub alias: String,
    pub host: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
}

/// A question of ssh's that waits for the user.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SshPrompt {
    pub id: String,
    /// The server it is asked for. One that is only tried out has no ID that
    /// is known elsewhere.
    pub connection_id: String,
    pub kind: SshPromptKind,
    /// ssh's own words.
    pub text: String,
    /// The user started the connection. Else it is asked when they want to see
    /// it.
    #[serde(default)]
    pub interactive: bool,
    /// Each command signs in again there, as on Windows.
    #[serde(default)]
    pub direct: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SshPromptKind {
    /// Whether the server is the one it says.
    HostKey {
        fingerprint: Option<String>,
    },
    /// Of a key.
    Passphrase,
    Password,
    #[serde(other)]
    Other,
}

/// What the socket of the servers says.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    /// How everything is. It takes the place of all that was said before.
    Snapshot {
        #[serde(default)]
        states: Vec<StateOf>,
        #[serde(default)]
        probes: Vec<ProbeOf>,
        #[serde(default)]
        prompts: Vec<SshPrompt>,
    },
    State(StateOf),
    Probe(ProbeOf),
    Prompt {
        prompt: SshPrompt,
    },
    /// It was answered, or nobody waits for the answer any more.
    PromptClosed {
        id: String,
    },
    /// The backend refuses the socket.
    Error {
        error: String,
    },
    /// The socket is gone. What it said may no longer be so.
    #[serde(skip)]
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StateOf {
    pub id: String,
    pub state: ServerState,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProbeOf {
    pub id: String,
    pub probe: Probe,
}

/// The user's answer to a prompt, `None` to cancel. It has no `Debug`: it may
/// be a password.
#[derive(Serialize)]
#[serde(tag = "type", rename = "prompt_answer")]
pub struct PromptAnswer {
    pub id: String,
    pub answer: Option<String>,
}
