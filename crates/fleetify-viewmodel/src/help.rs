//! What `/help` lists (`help-dialog.tsx`): the shortcuts that work in this app,
//! and the slash commands.

use fleetify_client::protocol::SlashCommand;

use crate::agents::commands::{
    self, OF_CLAUDE_CODE, OF_CODEX, OF_EVERY_SESSION, OF_FLEET, OF_MODES,
};
use crate::fleet::face::agent_name;

/// The parts of the dialog, by what is over each.
pub const TABS: [&str; 3] = ["Keyboard Shortcuts", "Fleet Commands", "Session Commands"];

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Help {
    pub shortcuts: Vec<HelpShortcuts>,
    /// What the user can tell Fleet.
    pub fleet: Vec<HelpCommand>,
    pub session: Vec<HelpCommands>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HelpShortcuts {
    pub title: String,
    pub rows: Vec<HelpShortcut>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HelpShortcut {
    pub does: String,
    /// As the system writes them.
    pub keys: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HelpCommands {
    pub title: String,
    /// The agent whose they are. The first group is of all.
    pub tool: Option<String>,
    pub rows: Vec<HelpCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HelpCommand {
    /// With its slash.
    pub name: String,
    pub about: String,
}

impl Help {
    /// For a chat with the agent `tool`, which says itself what more it takes:
    /// `listed`.
    pub fn of(is_mac: bool, tool: &str, listed: &[SlashCommand]) -> Self {
        Self {
            shortcuts: shortcuts(is_mac),
            fleet: OF_FLEET.iter().map(row).collect(),
            session: of_sessions(tool, listed),
        }
    }
}

const OF_GROK: commands::Table = &[
    ("/compact", "Compact the conversation history"),
    ("/context", "View context-window usage"),
    ("/memory", "View CLAUDE.md memory files"),
    ("/flush", "Flush conversation memory to disk now"),
    ("/dream", "Trigger an offline memory-consolidation pass"),
    ("/plugins", "Manage plugins"),
    ("/session-info", "Show session info"),
    ("/imagine", "Generate an image from text"),
    ("/always-approve", "Toggle always-approve mode"),
    ("/feedback", "Send feedback about the session"),
];

const OF_COPILOT: commands::Table = &[
    ("/compact", "Summarize history to reduce context"),
    ("/context", "Show context-window usage"),
    ("/init", "Initialize Copilot custom instructions"),
    ("/memory", "View CLAUDE.md memory files"),
    ("/research", "Deep-research investigation"),
    ("/review", "Run the code-review agent"),
    (
        "/security-review",
        "Analyze pending changes for vulnerabilities",
    ),
    ("/sandbox", "Configure shell-command sandboxing"),
    ("/session", "Show / manage sessions"),
    ("/add-dir", "Add a directory to the file-access allowlist"),
];

const OF_OPENCODE: commands::Table = &[
    ("/init", "Create or update AGENTS.md"),
    ("/review", "Review changes"),
    ("/goal", "Keep working until an objective is met"),
    ("/automation", "Create or manage the project's automations"),
    ("/compact", "Compact the current session"),
];

const OF_HERMES: commands::Table = &[
    ("/tools", "List available tools"),
    ("/context", "Show context usage"),
    ("/compact", "Compress the conversation context"),
    ("/steer", "Steer the running agent"),
    ("/queue", "Queue a follow-up message"),
    ("/reset", "Start a new session"),
    ("/version", "Show version info"),
];

const CODEX_ITSELF: commands::Table = &[("/review", "Review your uncommitted changes")];

fn row((name, about): &(&str, &str)) -> HelpCommand {
    HelpCommand {
        name: (*name).to_owned(),
        about: (*about).to_owned(),
    }
}

fn of_sessions(tool: &str, listed: &[SlashCommand]) -> Vec<HelpCommands> {
    let agents: [(&str, &[commands::Table]); 6] = [
        ("claude-code", &[OF_CLAUDE_CODE]),
        ("grok-build", &[OF_GROK]),
        ("github-copilot", &[OF_COPILOT]),
        ("opencode", &[OF_OPENCODE]),
        ("hermes-agent", &[OF_HERMES]),
        ("codex-cli", &[OF_CODEX, CODEX_ITSELF]),
    ];
    let all: Vec<_> = [OF_MODES, OF_EVERY_SESSION]
        .into_iter()
        .flatten()
        .map(row)
        .collect();
    let of_agent = |agent: &str, own: &[commands::Table]| {
        let mut rows: Vec<HelpCommand> = Vec::new();
        let own = own.iter().copied().flatten().map(row);
        let live = listed.iter().filter(|_| agent == tool);
        let live = live.map(|command| HelpCommand {
            name: format!("/{}", command.name),
            about: command.description.clone(),
        });
        for command in own.chain(live) {
            if all.iter().chain(&rows).all(|had| had.name != command.name) {
                rows.push(command);
            }
        }
        HelpCommands {
            title: match agent_name(agent) {
                "" => agent.to_uppercase(),
                name => name.to_uppercase(),
            },
            tool: Some(agent.to_owned()),
            rows,
        }
    };
    let mut groups: Vec<_> = agents
        .iter()
        .map(|(agent, own)| of_agent(agent, own))
        .collect();
    if agents.iter().all(|(agent, _)| *agent != tool) {
        groups.push(of_agent(tool, &[]));
    }
    groups.retain(|group| !group.rows.is_empty());
    let first = HelpCommands {
        title: "WORKS IN EVERY AGENT".to_owned(),
        tool: None,
        rows: all,
    };
    [first].into_iter().chain(groups).collect()
}

/// Those that do something in this app.
fn shortcuts(is_mac: bool) -> Vec<HelpShortcuts> {
    let new = if is_mac { "Mod N" } else { "Mod T" };
    let groups: [(&str, &[(&str, &str)]); 4] = [
        (
            "NAVIGATION",
            &[
                ("Switch to agent 1–9", "Mod 1–9"),
                ("New draft session", new),
                ("Close session (archive)", "Mod W"),
                ("Back to Fleet (when not typing or streaming)", "Esc"),
                ("Open the command palette", "Mod K"),
            ],
        ),
        (
            "LAYOUT & PANELS",
            &[
                ("Toggle sidebar", "Mod Shift S"),
                ("Toggle right panel", "Mod Shift ."),
                ("Preview panel", "Mod Shift P"),
                ("Diff panel", "Mod Shift D"),
                ("Files panel", "Mod Shift F"),
                ("Terminal panel", "Ctrl `"),
                ("Side chat", "Mod ;"),
            ],
        ),
        (
            "GIT & PRS",
            &[
                ("Commit & push", "Mod Shift Y"),
                ("Merge PR (squash)", "Mod Shift M"),
                ("Pull latest", "Mod Shift L"),
                ("Open PR in GitHub", "Mod Shift G"),
            ],
        ),
        ("AGENTS", &[("Abort all running agents", "Mod Shift A")]),
    ];
    let row = |(does, keys): &(&str, &str)| HelpShortcut {
        does: (*does).to_owned(),
        keys: written(keys, is_mac),
    };
    groups
        .into_iter()
        .map(|(title, rows)| HelpShortcuts {
            title: title.to_owned(),
            rows: rows.iter().map(row).collect(),
        })
        .collect()
}

/// `keys` as the system writes them: `⌘⇧S` on a Mac, `Ctrl+Shift+S` elsewhere.
fn written(keys: &str, is_mac: bool) -> String {
    let key = |key| match (key, is_mac) {
        ("Mod", true) => "⌘",
        ("Shift", true) => "⇧",
        ("Ctrl", true) => "⌃",
        ("Mod", false) => "Ctrl",
        (key, _) => key,
    };
    let keys: Vec<_> = keys.split(' ').map(key).collect();
    keys.join(if is_mac { "" } else { "+" })
}
