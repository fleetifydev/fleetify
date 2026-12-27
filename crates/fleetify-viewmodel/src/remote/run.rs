//! Which agents run on a server or use its tools, and what a server allows
//! them (`lib/remote-run.ts`). The backend decides that again; its words are
//! the same, so that the app can say it ahead.

use fleetify_client::protocol::{ServerPolicy, Session};

use crate::agents::models::AUTO;
use crate::agents::{Kind, Lineup};
use crate::remote::Servers;

/// What the server that a session runs on lets its agent do (`modeCap`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeCap {
    policy: ServerPolicy,
    server: String,
    tool: String,
}

impl ModeCap {
    /// None for a session that runs here, or whose server was removed.
    pub fn of(session: &Session, servers: &Servers) -> Option<Self> {
        let id = session.remote_connection_id.as_deref();
        let server = servers.get(id.filter(|_| session.exec_mode == "ssh")?)?;
        Some(Self {
            policy: server.setup.policy,
            server: server.setup.name.clone(),
            tool: session.tool.clone(),
        })
    }

    pub fn allows(&self, mode: &str) -> bool {
        capped(self.policy, mode, &self.tool) == mode
    }

    /// Why it doesn't allow all of them, if it doesn't.
    pub fn reason(&self) -> Option<String> {
        let server = &self.server;
        match self.policy {
            ServerPolicy::Full => None,
            ServerPolicy::Ask => Some(format!(
                "Commands on {server} ask first, so this session can't skip approvals."
            )),
            ServerPolicy::ReadOnly if self.allows("plan") => Some(format!(
                "{server} is read only, so this session stays in plan mode."
            )),
            ServerPolicy::ReadOnly => Some(format!(
                "{server} is read only, so this session asks first and anything but a read is \
                 turned down."
            )),
        }
    }
}

/// The agents with a program of their own that run on a server, and what they
/// are called there.
const RUN: [(&str, &str); 15] = [
    ("claude-code", "Claude Code"),
    ("codex-cli", "Codex"),
    ("opencode", "OpenCode"),
    ("grok-build", "Grok Build"),
    ("github-copilot", "GitHub Copilot CLI"),
    ("kimi-code", "Kimi Code"),
    ("hermes-agent", "Hermes Agent"),
    ("kilo-cli", "Kilo CLI"),
    ("kiro-cli", "Kiro CLI"),
    ("cline-cli", "Cline"),
    ("qwen-code", "Qwen Code"),
    ("goose", "Goose"),
    ("oh-my-pi", "oh-my-pi"),
    ("openclaw", "OpenClaw"),
    ("pi-agent", "Pi"),
];

/// What the agent `id` is called on a server, where it has a program there.
pub(super) fn name_there(id: &str) -> Option<&'static str> {
    let known = RUN.iter().find(|(known, _)| *known == id);
    known.map(|(_, name)| *name)
}

const NO_ANTIGRAVITY: &str =
    "Antigravity can't run on a server. Pick another agent for this session, or run it here.";
const NO_AUTO: &str = "Auto can't run on a server yet. Pick an agent for this session.";
const UNKNOWN_AGENT: &str = "This agent can't use servers.";
const IN_A_CONTAINER: &str = "Servers aren't available in container sessions yet.";

/// Why a session of the agent `tool` can't run on a server, if it can't. An
/// agent that isn't known passes: the backend refuses it then.
pub fn no_run(tool: &str, lineup: &Lineup) -> Option<String> {
    if tool == AUTO {
        return Some(NO_AUTO.to_owned());
    }
    if RUN.iter().any(|(id, _)| *id == tool) {
        return None;
    }
    if matches!(tool, "antigravity-cli" | "antigravity-sdk") {
        return Some(NO_ANTIGRAVITY.to_owned());
    }
    let agent = lineup.agents.iter().find(|agent| agent.spec.id == tool)?;
    (agent.spec.kind == Kind::Cli).then(|| {
        format!(
            "{} can't run on a server yet. Pick another agent for this session, or run it here.",
            agent.spec.display_name
        )
    })
}

/// Why the agent `tool` can't use the tools of a server, if it can't.
/// `runs_at` is a session's `exec_mode`.
pub fn no_tools(tool: &str, runs_at: &str, lineup: &Lineup) -> Option<String> {
    if !matches!(runs_at, "host" | "ssh") {
        return Some(IN_A_CONTAINER.to_owned());
    }
    let agent = lineup.agents.iter().find(|agent| agent.spec.id == tool);
    let Some(tools) = agent.and_then(|agent| agent.capabilities.server_tools.as_ref()) else {
        return Some(UNKNOWN_AGENT.to_owned());
    };
    (tools.kind == "none").then(|| tools.reason.clone())
}

/// The mode that the agent `tool` has on a server with `policy`, where it is to
/// have `mode`: that one, unless the server allows less.
pub fn capped<'a>(policy: ServerPolicy, mode: &'a str, tool: &str) -> &'a str {
    // What it has where the server is read only, and where commands ask first;
    // and what is allowed there.
    let (read_only, asking, allowed): (_, _, &[_]) = match tool {
        "grok-build" => ("plan", "default", &["plan", "default", "acceptEdits"]),
        "github-copilot" | "kimi-code" => ("plan", "ask", &["plan", "ask"]),
        "opencode" => ("plan", "build", &["plan", "build"]),
        "hermes-agent" => ("default", "default", &["default"]),
        _ => ("plan", "default", &["plan", "default", "untrusted"]),
    };
    match policy {
        ServerPolicy::Full => mode,
        ServerPolicy::ReadOnly => read_only,
        ServerPolicy::Ask if allowed.contains(&mode) => mode,
        ServerPolicy::Ask => asking,
    }
}
