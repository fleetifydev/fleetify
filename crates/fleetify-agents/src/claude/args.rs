//! The host-independent core of a `claude` command line.
//!
//! [`ArgsBuilder`] writes the flags every host passes the same way, one
//! method per flag group. A host calls them in the order it wants them, and
//! [`ArgsBuilder::push`] adds its own flags between them (MCP config, tool
//! lists, sub-agents), so the command line comes out in exactly the order the
//! host built it.

use crate::transport::Launch;

/// The program every launch names.
pub const PROGRAM: &str = "claude";

/// The MCP tool name Claude Code's `--permission-prompt-tool` takes for its
/// stdio route: prompts come back as `can_use_tool` control requests.
pub const STDIO_PROMPT_TOOL: &str = "stdio";

/// How Claude Code asks for permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptRoute<'a> {
    /// Through an MCP tool the host serves: `--permission-prompt-tool <name>`.
    McpTool(&'a str),
    /// Over stdio: `can_use_tool` control requests on stdout, answered with
    /// `control_response` on stdin, which then carries stream-json input
    /// (`--input-format stream-json --permission-prompt-tool stdio`).
    Stdio,
}

/// Claude Code's own name for a permission mode: the modes it knows by name,
/// and `bypassPermissions` for the two names of skipping every prompt. Any
/// other mode is `default`.
pub fn cli_mode(mode: &str) -> &'static str {
    match mode {
        "bypassPermissions" | "dangerouslySkipPermissions" => "bypassPermissions",
        "acceptEdits" => "acceptEdits",
        "plan" => "plan",
        "dontAsk" => "dontAsk",
        _ => "default",
    }
}

/// Effort picker → Claude CLI `--effort` level. Returns `None` when the
/// model has no effort lever (Haiku) or no effort was chosen. Claude Code
/// auto-falls-back for levels a model doesn't support (e.g. xhigh→high on
/// Sonnet), so we only special-case Haiku + the empty/unknown input.
pub fn effort_to_claude(effort: &str, model: &str) -> Option<&'static str> {
    if model.contains("haiku") {
        return None;
    }
    match effort {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "extra_high" => Some("xhigh"),
        "max" => Some("max"),
        // ULTRA CODE is a Fleetify-only top tier; Claude has no reasoning level
        // above `max`, so it maps to max (its distinct identity is UI-only).
        "ultra_code" => Some("max"),
        _ => None,
    }
}

/// A `claude` command line, program first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgsBuilder {
    args: Vec<String>,
}

impl Default for ArgsBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ArgsBuilder {
    /// `claude -p --output-format stream-json --verbose
    /// --include-partial-messages`: a print-mode turn that streams every
    /// message and partial message as JSON. The prompt is never an argument:
    /// it goes in on stdin.
    pub fn new() -> Self {
        Self {
            args: vec![
                PROGRAM.into(),
                "-p".into(),
                "--output-format".into(),
                "stream-json".into(),
                "--verbose".into(),
                "--include-partial-messages".into(),
            ],
        }
    }

    /// Adds one argument of the host's own.
    pub fn push(&mut self, arg: impl Into<String>) -> &mut Self {
        self.args.push(arg.into());
        self
    }

    /// `--resume <id>`: go on with that conversation.
    pub fn resume(&mut self, conversation_id: &str) -> &mut Self {
        self.push("--resume").push(conversation_id)
    }

    /// `--continue`: go on with the newest conversation in the folder.
    pub fn continue_latest(&mut self) -> &mut Self {
        self.push("--continue")
    }

    /// `--model <model>`.
    pub fn model(&mut self, model: &str) -> &mut Self {
        self.push("--model").push(model)
    }

    /// `--name <name>`: the name the CLI gives the session.
    pub fn name(&mut self, name: &str) -> &mut Self {
        self.push("--name").push(name)
    }

    /// `--system-prompt <prompt>`.
    pub fn system_prompt(&mut self, prompt: &str) -> &mut Self {
        self.push("--system-prompt").push(prompt)
    }

    /// The permission mode the caller fixed ([`cli_mode`]). Always named,
    /// never left out: without a flag, a `defaultMode` in the user's or the
    /// project's Claude settings picks the mode, and can pick a wider one.
    /// Skipping every prompt is `--dangerously-skip-permissions`.
    pub fn permission_mode(&mut self, mode: &str) -> &mut Self {
        match cli_mode(mode) {
            "bypassPermissions" => self.skip_permissions(),
            named => self.push("--permission-mode").push(named),
        }
    }

    /// `--dangerously-skip-permissions`: no prompt at all.
    pub fn skip_permissions(&mut self) -> &mut Self {
        self.push("--dangerously-skip-permissions")
    }

    /// How the CLI asks for permission ([`PromptRoute`]).
    pub fn prompt_route(&mut self, route: PromptRoute<'_>) -> &mut Self {
        match route {
            PromptRoute::McpTool(tool) => self.push("--permission-prompt-tool").push(tool),
            PromptRoute::Stdio => self
                .push("--input-format")
                .push("stream-json")
                .push("--permission-prompt-tool")
                .push(STDIO_PROMPT_TOOL),
        }
    }

    /// `--effort <level>` for the effort picker's `effort` on `model`, when
    /// the model has one ([`effort_to_claude`]).
    pub fn effort(&mut self, effort: &str, model: &str) -> &mut Self {
        if let Some(level) = effort_to_claude(effort, model) {
            self.push("--effort").push(level);
        }
        self
    }

    /// The command line, program first.
    pub fn finish(self) -> Vec<String> {
        self.args
    }

    /// The command line as a [`Launch`]: the program, then its arguments.
    pub fn into_launch(self) -> Launch {
        let mut args = self.args;
        let program = args.remove(0);
        Launch::new(program, args)
    }
}
