//! When a hook can run (`lib/hook-triggers.ts`).

/// Something in an agent's work that a hook can run at.
#[derive(Debug, PartialEq, Eq)]
pub struct Trigger {
    /// The backend's name for it.
    pub id: &'static str,
    /// Whether it can be for some tools only.
    pub is_for_tools: bool,
    /// What each agent that has it calls it.
    names: &'static [(&'static str, &'static str)],
}

impl Trigger {
    /// What `agent` calls it, if it has it.
    pub fn name(&self, agent: &str) -> Option<&'static str> {
        let mut names = self.names.iter();
        names.find(|(id, _)| *id == agent).map(|(_, name)| *name)
    }
}

const TRIGGERS: &[Trigger] = &[
    Trigger {
        id: "pre_tool_use",
        is_for_tools: true,
        names: &[
            ("claude-code", "PreToolUse"),
            ("codex-cli", "PreToolUse"),
            ("kimi-code", "PreToolUse"),
            ("antigravity-cli", "PreToolUse"),
            ("github-copilot", "preToolUse"),
        ],
    },
    Trigger {
        id: "post_tool_use",
        is_for_tools: true,
        names: &[
            ("claude-code", "PostToolUse"),
            ("codex-cli", "PostToolUse"),
            ("kimi-code", "PostToolUse"),
            ("antigravity-cli", "PostToolUse"),
            ("github-copilot", "postToolUse"),
        ],
    },
    Trigger {
        id: "user_prompt_submit",
        is_for_tools: false,
        names: &[
            ("claude-code", "UserPromptSubmit"),
            ("codex-cli", "UserPromptSubmit"),
            ("kimi-code", "UserPromptSubmit"),
            ("github-copilot", "userPromptSubmitted"),
        ],
    },
    Trigger {
        id: "session_start",
        is_for_tools: false,
        names: &[
            ("claude-code", "SessionStart"),
            ("codex-cli", "SessionStart"),
            ("kimi-code", "SessionStart"),
            ("github-copilot", "sessionStart"),
        ],
    },
    Trigger {
        id: "session_end",
        is_for_tools: false,
        names: &[
            ("claude-code", "SessionEnd"),
            ("kimi-code", "SessionEnd"),
            ("github-copilot", "sessionEnd"),
        ],
    },
    Trigger {
        id: "stop",
        is_for_tools: false,
        names: &[
            ("claude-code", "Stop"),
            ("codex-cli", "Stop"),
            ("kimi-code", "Stop"),
            ("antigravity-cli", "Stop"),
            ("github-copilot", "agentStop"),
        ],
    },
    Trigger {
        id: "before_model",
        is_for_tools: false,
        names: &[("antigravity-cli", "PreInvocation")],
    },
    Trigger {
        id: "after_model",
        is_for_tools: false,
        names: &[("antigravity-cli", "PostInvocation")],
    },
    Trigger {
        id: "pre_compact",
        is_for_tools: false,
        names: &[
            ("claude-code", "PreCompact"),
            ("codex-cli", "PreCompact"),
            ("kimi-code", "PreCompact"),
            ("github-copilot", "preCompact"),
        ],
    },
    Trigger {
        id: "notification",
        is_for_tools: false,
        names: &[
            ("claude-code", "Notification"),
            ("kimi-code", "Notification"),
            ("github-copilot", "notification"),
        ],
    },
];

/// What Hermes's gateway calls a hook at.
pub const GATEWAY_EVENTS: [&str; 7] = [
    "agent:start",
    "agent:step",
    "agent:end",
    "session:start",
    "session:end",
    "session:reset",
    "gateway:startup",
];

/// What a hook of `agent` can run at, with the agent's own names.
pub(super) fn triggers(agent: &str) -> impl Iterator<Item = (&'static Trigger, &'static str)> + '_ {
    let named = |trigger: &'static Trigger| Some((trigger, trigger.name(agent)?));
    TRIGGERS.iter().filter_map(named)
}

/// The command that runs a file called `name`, which is `${file}` in it.
pub fn command_for(name: &str) -> &'static str {
    let name = name.to_lowercase();
    match name.rsplit('.').next().unwrap_or_default() {
        "py" => "python3 ${file}",
        "sh" => "bash ${file}",
        "ts" => "bun ${file}",
        "js" | "mjs" | "cjs" => "node ${file}",
        _ => "${file}",
    }
}
