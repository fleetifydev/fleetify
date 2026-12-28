//! What is said of a server (`settings/remote/labels.ts`, `probe-line.tsx`,
//! `components/remote/status.ts`, `remote-prompt-dialog.tsx`).

use fleetify_client::protocol::{
    ConfigHost, Probe, ProbedAgent, Server, ServerMode, ServerPolicy, ServerSetup, ServerState,
    SessionRef, SshPrompt, SshPromptKind, WindowsProbe,
};
use fleetify_client::ClientError;
use serde_json::Value;

use crate::settings::providers::{Standing, Tone};

pub const MODES: [(ServerMode, &str); 2] = [
    (ServerMode::Run, "Run on server"),
    (ServerMode::Attach, "Attach"),
];

pub const POLICIES: [(ServerPolicy, &str); 3] = [
    (ServerPolicy::ReadOnly, "Read only"),
    (ServerPolicy::Ask, "Ask first"),
    (ServerPolicy::Full, "Full"),
];

/// What sessions do on a server unless the user says otherwise.
pub fn defaults(setup: &ServerSetup) -> String {
    let mode = named(&MODES, setup.default_mode);
    let policy = named(&POLICIES, setup.policy);
    format!("New sessions: {mode} · Commands: {policy}")
}

fn named<T: PartialEq + Copy>(all: &[(T, &'static str)], one: T) -> &'static str {
    let mut all = all.iter();
    all.find(|(id, _)| *id == one).map_or("", |(_, name)| *name)
}

/// Where a server is, with its system once that is known.
pub fn place(server: &Server) -> String {
    let mut place = destination(&server.setup);
    let system = server.probe.as_ref().map(system).unwrap_or_default();
    if !system.is_empty() {
        place = format!("{place} · {system}");
    }
    place
}

/// `user@host:port`, or the host of the ssh config.
pub fn destination(setup: &ServerSetup) -> String {
    let user = setup.user.as_ref().map(|user| format!("{user}@"));
    let user = user.unwrap_or_default();
    if let Some(alias) = &setup.ssh_alias {
        return format!("{user}{alias} (from ~/.ssh/config)");
    }
    let port = setup.port.map(|port| format!(":{port}"));
    let host = setup.host.as_deref().unwrap_or_default();
    format!("{user}{host}{}", port.unwrap_or_default())
}

/// What the ssh config says of a host. Empty where that is nothing.
pub fn where_it_is(host: &ConfigHost) -> String {
    if host.host.is_none() && host.user.is_none() && host.port.is_none() {
        return String::new();
    }
    let user = host.user.as_ref().map(|user| format!("{user}@"));
    let port = host.port.map(|port| format!(" · port {port}"));
    format!(
        "{}{}{}",
        user.unwrap_or_default(),
        host.host.as_ref().unwrap_or(&host.alias),
        port.unwrap_or_default(),
    )
}

/// The system of a server, as `Ubuntu 24.04 x86_64`. Empty where it told
/// nothing.
fn system(probe: &Probe) -> String {
    let parts = [&*probe.os, &*probe.arch];
    let told: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    told.join(" ")
}

/// What is said once ssh got in to a server that was tried out.
pub fn reached(probe: &Probe) -> String {
    let system = system(probe);
    if system.is_empty() {
        "Connected".to_owned()
    } else {
        format!("Connected — {system}")
    }
}

/// How the connection stands.
pub fn standing(state: &ServerState) -> Standing {
    match state {
        ServerState::Connected {
            latency_ms: Some(ms),
        } => Standing::new(Tone::Good, format!("Connected · {ms} ms")),
        ServerState::Connected { latency_ms: None } => Standing::new(Tone::Good, "Connected"),
        ServerState::Connecting => Standing::new(Tone::Pending, "Connecting…"),
        ServerState::NeedsYou { .. } => Standing::new(Tone::Pending, "Needs you"),
        ServerState::Error { why, .. } => Standing::new(Tone::Bad, &*why.message),
        ServerState::Disconnected => Standing::new(Tone::Idle, "Not connected"),
    }
}

/// What is done with the connection to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Connect,
    Disconnect,
    /// Look again what there is.
    Probe,
}

/// What a press on a server's button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Run(Deed),
    /// Shows ssh's question that has this ID.
    Ask(String),
}

/// The one thing to do about a connection as it stands, under its name.
pub fn next_step(state: &ServerState) -> (&'static str, Step) {
    match state {
        ServerState::Disconnected => ("Connect", Step::Run(Deed::Connect)),
        ServerState::Error { .. } => ("Retry", Step::Run(Deed::Connect)),
        ServerState::Connected { .. } => ("Disconnect", Step::Run(Deed::Disconnect)),
        // Disconnecting stops the attempt.
        ServerState::Connecting => ("Cancel", Step::Run(Deed::Disconnect)),
        ServerState::NeedsYou { prompt_id } => ("Open", Step::Ask(prompt_id.clone())),
    }
}

/// What is said under an error that the app deals with by itself.
pub fn retry_note(state: &ServerState) -> Option<&'static str> {
    matches!(state, ServerState::Error { retrying: true, .. })
        .then_some("Fleetify will try again shortly.")
}

/// What there is on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The agents, each with whether the user has to sign in to it there.
    pub agents: Vec<(String, bool)>,
    /// What keeps agents or git from working there.
    pub blocker: Option<&'static str>,
}

pub fn found(probe: &Probe) -> Found {
    let installed = probe.agents.iter().filter(|agent| agent.path.is_some());
    let agents = installed.map(|agent| {
        let name = agent_name(agent);
        match agent.signed_in {
            Some(true) => (format!("{name} ✓ signed in"), false),
            Some(false) => (format!("{name} — sign in"), true),
            None => (name.to_owned(), false),
        }
    });
    Found {
        agents: agents.collect(),
        blocker: probe.windows.as_ref().and_then(blocker),
    }
}

fn blocker(windows: &WindowsProbe) -> Option<&'static str> {
    if !windows.full_language {
        return Some(
            "PowerShell here runs in Constrained Language mode, so Fleetify can't run anything on \
             this server.",
        );
    }
    let has_git = windows.git.as_ref().is_some_and(|git| !git.is_empty());
    (!has_git)
        .then_some("Git for Windows isn't installed here. Claude Code and the Git panel need it.")
}

/// An agent's name, or that of its program where the app doesn't know it
/// (`providerName`).
fn agent_name(agent: &ProbedAgent) -> &str {
    match &*agent.provider_id {
        "claude-code" => "Claude Code",
        "codex-cli" => "Codex",
        "grok-build" => "Grok Build",
        "kimi-code" => "Kimi Code",
        "antigravity-cli" => "Antigravity CLI",
        "antigravity-sdk" => "Antigravity SDK",
        "opencode" => "OpenCode",
        "github-copilot" => "GitHub Copilot",
        "aider" => "Aider",
        "hermes-agent" => "Hermes Agent",
        "kilo-cli" => "Kilo CLI",
        "cline-cli" => "Cline",
        "qwen-code" => "Qwen Code",
        "goose" => "Goose",
        "kiro-cli" => "Kiro CLI",
        "oh-my-pi" => "oh-my-pi",
        "pi-agent" => "Pi",
        "openclaw" => "OpenClaw",
        _ => &agent.binary,
    }
}

/// Why a server that sessions use can't be removed.
pub fn in_use(server: &str, sessions: &[SessionRef]) -> String {
    let titles = sessions.iter().map(|session| match session.title.trim() {
        "" => "Untitled session",
        title => title,
    });
    let titles: Vec<_> = titles.collect();
    format!("These sessions use {server}: {}", titles.join(", "))
}

/// What to say of a call about servers that didn't work.
pub fn refusal(error: &ClientError) -> String {
    let ClientError::Refused { status, message } = error else {
        return error.to_string();
    };
    let message = message.trim();
    let answer: Value = serde_json::from_str(message).unwrap_or_default();
    let said = match &answer["error"] {
        Value::String(code) if code == "duplicate_name" => {
            "You already have a server with that name."
        }
        Value::String(error) => error,
        error => error["message"].as_str().unwrap_or(message),
    };
    if said.is_empty() {
        format!("The request failed ({status}).")
    } else {
        said.to_owned()
    }
}

/// How a question of ssh's is put to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// Whether to trust a server that is new.
    Trust {
        question: String,
        /// What the key is known by, under what it is called, else whatever
        /// ssh said of it.
        name: Option<String>,
        key: String,
    },
    /// Something to type.
    Answer {
        title: String,
        question: String,
        is_secret: bool,
        note: Option<&'static str>,
    },
}

impl Asked {
    /// `server` is the name of the one it is about. One that is only tried out
    /// has none.
    pub fn of(prompt: &SshPrompt, server: Option<&str>) -> Self {
        const PASSWORD: &str = "On Windows, Fleetify can't keep a password sign-in open. Add this \
                                server's key to ssh-agent to stay connected.";
        const PASSPHRASE: &str = "On Windows, every command signs in again. Fleetify keeps this \
                                  passphrase in memory until you disconnect; add the key to \
                                  ssh-agent to skip this.";
        if let SshPromptKind::HostKey { fingerprint } = &prompt.kind {
            let lines = prompt.text.lines().map(str::trim);
            let mut lines = lines.filter(|line| !line.is_empty());
            let question = lines.next().unwrap_or_default().to_owned();
            return match fingerprint {
                Some(key) => Self::Trust {
                    question,
                    name: Some(match key_type(&prompt.text) {
                        Some(of) => format!("{of} key fingerprint"),
                        None => "Key fingerprint".to_owned(),
                    }),
                    key: key.clone(),
                },
                None => Self::Trust {
                    question,
                    name: None,
                    key: lines.collect::<Vec<_>>().join("\n"),
                },
            };
        }
        let note = match prompt.kind {
            SshPromptKind::Passphrase => Some(PASSPHRASE),
            SshPromptKind::Password => Some(PASSWORD),
            _ => None,
        };
        Self::Answer {
            title: format!("Sign in to {}", server.unwrap_or("the server")),
            question: prompt.text.trim().to_owned(),
            is_secret: prompt.kind != SshPromptKind::Other,
            note: note.filter(|_| prompt.direct),
        }
    }
}

/// `ED25519` of a line "ED25519 key fingerprint is …".
fn key_type(text: &str) -> Option<&str> {
    text.lines().find_map(|line| {
        let (of, _) = line.split_once(" key fingerprint is")?;
        (!of.is_empty() && !of.contains(char::is_whitespace)).then_some(of)
    })
}
