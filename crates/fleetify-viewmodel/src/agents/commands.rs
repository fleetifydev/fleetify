//! The slash commands of a session's composer (`lib/slash-commands.ts`).

use fleetify_client::protocol::{PluginCommand, SlashCommand};

/// A slash command to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// With its slash.
    pub name: String,
    pub about: String,
    /// What it stands for, for one of a plugin.
    pub text: Option<Template>,
}

/// The text a plugin's command stands for, with gaps for what is typed after
/// the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    body: String,
    args: Vec<String>,
}

impl Template {
    /// The text with its gaps filled from `typed`.
    pub fn fill(&self, typed: &str) -> String {
        let words: Vec<_> = typed.split_whitespace().collect();
        let mut text = self.body.clone();
        for (at, name) in self.args.iter().enumerate() {
            let word = words.get(at).copied().unwrap_or_default();
            text = text.replace(&format!("{{{{{name}}}}}"), word);
        }
        text.replace("{{args}}", typed)
    }
}

/// Commands with their slash, and what each does.
pub(crate) type Table = &'static [(&'static str, &'static str)];

/// What the app itself does for every agent.
pub(crate) const OF_FLEET: Table = &[
    ("/new", "Launch a new agent"),
    ("/stop", "Stop an agent — /stop @name or /stop all"),
    ("/restart", "Restart an agent — /restart @name"),
    ("/status", "Show fleet status in chat"),
    (
        "/compact",
        "Summarize the fleet conversation with the fleet model",
    ),
    ("/mcp", "Show MCP server status across the fleet"),
    ("/help", "Show tips and keyboard shortcuts"),
    ("/prompts", "Browse & send a saved prompt"),
    ("/context", "Show context window usage"),
    ("/model", "Switch model — opens the model picker"),
];

pub(crate) const OF_MODES: Table = &[
    ("/plan", "Switch to plan mode (read-only)"),
    ("/yolo", "Bypass approvals (YOLO)"),
];

pub(crate) const OF_CLAUDE_CODE: Table = &[
    ("/compact", "Summarize conversation to free context"),
    ("/context", "Show context window usage"),
    ("/review", "Review a pull request (or uncommitted changes)"),
    (
        "/security-review",
        "Analyze pending changes for vulnerabilities",
    ),
    ("/init", "Generate a CLAUDE.md project guide"),
    (
        "/code-review",
        "Review the diff for bugs + cleanups (add --fix to apply)",
    ),
    ("/simplify", "Cleanup-only review of the changed code"),
    ("/verify", "Build, run, and verify the app"),
    ("/run", "Launch and drive the app"),
    (
        "/deep-research",
        "Fan-out web research with a cited synthesis",
    ),
    ("/diff", "Show uncommitted working-tree changes"),
    ("/memory", "View CLAUDE.md memory files"),
];

pub(crate) const OF_CODEX: Table = &[(
    "/compact",
    "Summarize visible conversation (auto-confirmed)",
)];

pub(crate) const OF_EVERY_SESSION: Table = &[
    ("/hooks", "Show configured lifecycle hooks for this session"),
    ("/skills", "Show installed skills available to this session"),
    ("/usage", "Show token usage and cost for this session"),
    ("/permissions", "Change the session's permission mode"),
    ("/mcp", "Show MCP server status for this session"),
    ("/model", "Switch model — opens the model picker"),
    ("/prompts", "Browse & send a saved prompt"),
];

/// The commands of a session that isn't started yet.
pub fn of_draft() -> Vec<Command> {
    OF_FLEET.iter().map(own).collect()
}

/// One of the app's own.
fn own((name, about): &(&str, &str)) -> Command {
    Command {
        name: (*name).to_owned(),
        about: (*about).to_owned(),
        text: None,
    }
}

/// The commands of a session that `tool` runs: those of `plugins`, the app's
/// own, then those the agent lists. The first of a name is the one.
pub fn of_session(tool: &str, plugins: &[PluginCommand], listed: &[SlashCommand]) -> Vec<Command> {
    let of_tool = match tool {
        "claude-code" => OF_CLAUDE_CODE,
        "codex-cli" => OF_CODEX,
        _ => &[],
    };
    let of_session = || [OF_MODES, of_tool, OF_EVERY_SESSION].into_iter().flatten();
    // The session's own is listed where the session's are.
    let of_fleet = OF_FLEET
        .iter()
        .filter(|(name, _)| of_session().all(|(own, _)| own != name));

    let plugins = plugins.iter().map(|command| Command {
        name: format!("/{}", command.name),
        about: if command.description.is_empty() {
            format!("From {}", command.name)
        } else {
            command.description.clone()
        },
        text: Some(Template {
            body: command.body.clone(),
            args: command.args.clone(),
        })
        .filter(|text| !text.body.is_empty()),
    });
    let own = of_fleet.chain(of_session()).map(own);
    let listed = listed.iter().map(|command| Command {
        name: format!("/{}", command.name),
        about: command.description.clone(),
        text: None,
    });
    let mut all: Vec<Command> = Vec::new();
    for command in plugins.chain(own).chain(listed) {
        if all.iter().all(|had| had.name != command.name) {
            all.push(command);
        }
    }
    all
}
