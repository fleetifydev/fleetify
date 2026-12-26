//! What the chat says of an agent's tool calls: a line for each, a line for
//! several, and what goes on right now.

pub mod detail;
mod icons;
mod shell;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use url::Url;

pub use icons::icon;
pub use shell::{command_line, shorten_paths, without_wrapper};

use crate::js;
use crate::tool_names::{humanized, server_tool};

/// Who the lines name.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    /// The server attached as a slug.
    pub server: &'a dyn Fn(&str) -> String,
    /// The title of a session, by its ID.
    pub agent: &'a dyn Fn(&str) -> Option<String>,
}

/// The line of one tool call: "Edited page.tsx +3 −1".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "StepLine"))]
pub struct Line {
    pub verb: String,
    /// What it acted on.
    pub target: Option<String>,
    /// Whether the target is code, in the font of it.
    pub mono: bool,
    /// The lines it wrote and took out, where it changed a file.
    pub added: Option<usize>,
    pub removed: Option<usize>,
}

impl Line {
    fn new(verb: impl Into<String>) -> Self {
        Self {
            verb: verb.into(),
            ..Self::default()
        }
    }

    fn on(verb: impl Into<String>, target: impl Into<String>) -> Self {
        let target = target.into();
        Self {
            target: (!target.is_empty()).then_some(target),
            ..Self::new(verb)
        }
    }

    fn mono(verb: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            mono: true,
            ..Self::on(verb, target)
        }
    }

    /// The line of a call of `tool` with `input`.
    pub fn of(tool: &str, input: &Value, names: Names<'_>) -> Self {
        if server_tool(tool).is_some() {
            let verb = humanized(tool, names.server);
            let argument = ["command", "path", "pattern", "remote_path"]
                .iter()
                .find_map(|key| input[key].as_str().filter(|text| !text.is_empty()));
            return match argument {
                Some(argument) => Self::mono(verb, js::head(first_line(argument), 80)),
                None => Self::new(verb),
            };
        }
        if is_messaging(tool, "send_message") {
            let to = js::trim(input["agent"].as_str().unwrap_or_default());
            if to.is_empty() {
                return Self::new("Sent a message");
            }
            let title = (names.agent)(to).filter(|title| !js::trim(title).is_empty());
            let who = title.map_or_else(|| to.to_owned(), |title| js::trim(&title).to_owned());
            return Self::on("Sent a message to", who);
        }
        if is_messaging(tool, "list_agents") {
            return Self::new("Listed the agents");
        }
        if tool.starts_with("mcp__") {
            return Self::of_mcp(tool, input);
        }
        Self::of_known(tool, input)
    }

    fn of_mcp(tool: &str, input: &Value) -> Self {
        let verb = humanized(tool, str::to_owned);
        let text = |key: &str| input[key].as_str().filter(|text| !text.is_empty());
        if let Some(url) = text("url") {
            return match Url::parse(url) {
                Ok(url) => Self::mono(verb, host(&url)),
                Err(_) => Self::new(verb),
            };
        }
        match text("selector") {
            Some(selector) => Self::mono(verb, js::head(selector, 40)),
            None => Self::new(verb),
        }
    }

    /// Of a tool the agents have themselves, by what it was given.
    fn of_known(tool: &str, input: &Value) -> Self {
        let given = |key: &str| input.get(key);
        if let Some(command) = given("command") {
            let line = command_line(&string(command));
            return shell::described(&line).unwrap_or_else(|| {
                if line.is_empty() {
                    Self::new("Ran a command")
                } else {
                    Self::mono("Ran", js::head(&line, 160))
                }
            });
        }
        if let Some(path) = given("file_path") {
            let path = string(path);
            let file = file_name(&path);
            let lines = |key: &str| {
                let text = js::text(&input[key]);
                if text.is_empty() {
                    0
                } else {
                    text.split('\n').count()
                }
            };
            return match tool {
                "Edit" | "MultiEdit" => Self {
                    added: Some(lines("new_string")),
                    removed: Some(lines("old_string")),
                    ..Self::on("Edited", file)
                },
                "Write" => Self {
                    added: Some(js::text(&input["content"]).split('\n').count()),
                    ..Self::on("Wrote", file)
                },
                "Read" => Self::on("Read", file),
                _ => Self::on("Opened", file),
            };
        }
        if let Some(pattern) = given("pattern") {
            let pattern = pretty_pattern(&string(pattern));
            let verb = match tool {
                "Glob" => "Found files matching",
                _ => "Searched for",
            };
            return Self::mono(verb, js::head(&pattern, 80));
        }
        if let Some(query) = given("query") {
            // Codex browses without one.
            let query = js::text(query);
            return match js::trim(&query) {
                "" => Self::new("Browsed the web"),
                query => Self::on("Searched the web for", js::head(query, 80)),
            };
        }
        if let Some(url) = given("url") {
            let text = string(url);
            let page = Url::parse(&text).map_or_else(
                |_| file_name(&text).to_owned(),
                |url| {
                    let path = url.path();
                    host(&url) + path.strip_suffix('/').unwrap_or(path)
                },
            );
            return Self::mono("Fetched", page);
        }
        if matches!(tool, "TodoWrite" | "TodoRead") {
            return Self::new("Updated the plan");
        }
        if let ("Agent", Some(task)) = (tool, given("description")) {
            return Self::on("Dispatched", js::head(&string(task), 80));
        }
        if let Some(prompt) = given("prompt") {
            return Self::new(js::head(&string(prompt), 90));
        }
        let name = if tool.is_empty() { "a tool" } else { tool };
        Self::new(format!("Used {}", humanized(name, str::to_owned)))
    }

    /// The whole line as text, for a tooltip and a screen reader.
    pub fn summary(&self) -> String {
        let target = match &self.target {
            Some(target) if self.verb.ends_with("for") && !self.mono => format!(" \"{target}\""),
            Some(target) => format!(" {target}"),
            None => String::new(),
        };
        let [added, removed] = [self.added, self.removed].map(Option::unwrap_or_default);
        let changed = if added > 0 || removed > 0 {
            let removed = self.removed.map(|lines| format!(" -{lines}"));
            format!("  +{added}{}", removed.unwrap_or_default())
        } else {
            String::new()
        };
        format!("{}{target}{changed}", self.verb)
    }
}

/// A value of a tool's input as text: nothing for none.
pub fn text_of(value: &Value) -> String {
    js::text(value)
}

/// `String(value)`.
fn string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        value => js::text(value),
    }
}

fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

fn host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// The last part of a path, or all of one that ends in a slash.
fn file_name(path: &str) -> &str {
    match path.rsplit('/').next() {
        Some("") | None => path,
        Some(name) => name,
    }
}

/// Whether `tool` is Fleetify's tool `name`, on its own or of a server.
fn is_messaging(tool: &str, name: &str) -> bool {
    let start = tool.strip_suffix(name);
    start.is_some_and(|start| start.is_empty() || start.ends_with("__"))
}

/// A search pattern as people read one: `a\|b` is "a | b".
fn pretty_pattern(pattern: &str) -> String {
    static GAPS: LazyLock<Regex> = LazyLock::new(|| shell::pattern(r"\s{2,}"));
    let pattern = pattern.replace("\\|", " | ");
    js::trim(&GAPS.replace_all(&pattern, " ")).to_owned()
}

/// What kind of work a tool does, in a word. Calls of one kind are told
/// together.
pub fn kind<'a>(tool: &'a str, tool_kind: Option<&str>) -> &'a str {
    let known = match tool {
        "Bash" | "run_command" => "Run",
        "Read" | "read_file" => "Read",
        "Edit" | "edit_file" => "Edit",
        "Write" | "write_file" => "Write",
        "Glob" | "glob" => "Glob",
        "Grep" | "grep" => "Search",
        "Agent" => "Agent",
        "WebFetch" => "Fetch",
        "WebSearch" => "Web",
        "TodoWrite" | "TodoRead" => "Tasks",
        "list_dir" => "List",
        _ if is_messaging(tool, "send_message") => "Message",
        _ if is_messaging(tool, "list_agents") => "Agents",
        _ => match server_tool(tool) {
            Some(server) if matches!(server.tool, "upload" | "download") => "Move",
            // Its tools have the names of Fleetify's own.
            Some(server) => return kind(server.tool, tool_kind),
            None => "",
        },
    };
    if !known.is_empty() {
        return known;
    }
    match tool_kind {
        Some("read") => "Read",
        Some("edit") => "Edit",
        Some("execute") => "Run",
        Some("search") => "Search",
        Some("fetch") => "Fetch",
        Some("move") => "Move",
        Some("delete") => "Delete",
        Some("think") => "Think",
        Some("other") => "Tool",
        _ if tool.is_empty() => "Tool",
        _ => tool,
    }
}

/// How many calls of different kinds are told as one group.
const MIXED: usize = 4;

/// The groups that calls made in a row show as, given the kind of each: all
/// together when they are few, else those of one kind.
pub fn groups(kinds: &[&str]) -> Vec<Range<usize>> {
    if kinds.len() <= MIXED {
        return if kinds.is_empty() {
            Vec::new()
        } else {
            std::iter::once(0..kinds.len()).collect()
        };
    }
    let mut start = 0;
    kinds
        .chunk_by(|one, next| one == next)
        .map(|run| {
            let group = start..start + run.len();
            start = group.end;
            group
        })
        .collect()
}

/// What several calls did, given the kind of each: "Read 3 files, ran a
/// command".
pub fn summary<'a>(kinds: impl IntoIterator<Item = &'a str>) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for kind in kinds {
        match counts.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, count)) => *count += 1,
            None => counts.push((kind, 1)),
        }
    }
    if counts.is_empty() {
        return "Used 0 tools".to_owned();
    }
    let phrases: Vec<_> = counts.iter().map(|(kind, n)| phrase(kind, *n)).collect();
    js::capitalised(&phrases.join(", "))
}

fn phrase(kind: &str, count: usize) -> String {
    let past: Cow<'_, str> = match kind {
        "Run" => "ran".into(),
        "Edit" => "edited".into(),
        "Write" => "wrote".into(),
        "Glob" => "globbed".into(),
        "Search" => "searched".into(),
        "Fetch" => "fetched".into(),
        "Web" => "searched the web".into(),
        "Tasks" => "updated".into(),
        "Agent" => "dispatched".into(),
        "Move" => "moved".into(),
        "Delete" => "deleted".into(),
        "Think" => "thought".into(),
        "Message" => "messaged".into(),
        "Agents" => "listed".into(),
        // "Read" too, which is its own past.
        other => other.to_lowercase().into(),
    };
    let (one, many) = match kind {
        "Edit" | "Write" | "Read" | "Move" | "Delete" => ("a file", "files"),
        "Run" => ("a command", "commands"),
        "Glob" => ("a pattern", "patterns"),
        "Search" => ("the code", "times"),
        "Fetch" => ("a request", "requests"),
        "Web" => ("the web", "the web"),
        "Tasks" => ("todos", "todos"),
        "Agent" | "Message" => ("an agent", "agents"),
        "Agents" => ("the agents", "agent lists"),
        _ => ("one thing", "things"),
    };
    if count == 1 {
        format!("{past} {one}")
    } else {
        format!("{past} {count} {many}")
    }
}

/// What a tool that runs is doing: "reading page.tsx".
pub fn live(tool: &str, input: &Value, names: Names<'_>) -> String {
    if server_tool(tool).is_some() {
        return format!("using {}", humanized(tool, names.server));
    }
    let name = tool.to_lowercase();
    let path = ["file_path", "path", "notebook_path"]
        .iter()
        .map(|key| &input[key])
        .find(|value| !value.is_null());
    let file = path
        .and_then(Value::as_str)
        .and_then(|path| path.rsplit(['/', '\\']).next())
        .filter(|file| !file.is_empty());
    let on = |verb: &str, alone: &str| match file {
        Some(file) => format!("{verb} {file}"),
        None => alone.to_owned(),
    };
    let doing = match &*name {
        "read" | "notebookread" => return on("reading", "reading"),
        "edit" | "multiedit" | "notebookedit" => return on("editing", "editing"),
        "write" => return on("creating", "creating a file"),
        "bash" | "powershell" | "shell" => "running a command",
        "grep" => "searching the code",
        "glob" => "finding files",
        "ls" | "listdir" => "listing files",
        "webfetch" => "reading a page",
        "websearch" => "searching the web",
        "task" | "agent" | "dispatch_to_agent" => "delegating to an agent",
        name if name.ends_with("send_message") => "messaging an agent",
        name if name.ends_with("list_agents") => "looking up the agents",
        "todowrite" | "todoread" => "planning",
        "exitplanmode" => "finishing the plan",
        name if name.contains("remember") || name.contains("memory") => "saving to memory",
        name if name.contains("recall") => "recalling memory",
        name if name.contains("review") => "reviewing changes",
        name if name.contains("commit") => "committing",
        name if name.contains("test") => "running tests",
        name if name.contains("build") || name.contains("compile") => "building",
        name if name.contains("install") => "installing packages",
        name if name.starts_with("mcp__") => {
            return format!("using {}", humanized(tool, str::to_owned).to_lowercase());
        }
        "" => "working",
        _ => return format!("running {tool}"),
    };
    doing.to_owned()
}

/// The file a tool that runs works on, to open.
pub fn live_file<'a>(tool: &str, input: &'a Value) -> Option<&'a str> {
    let on_files = [
        "read",
        "edit",
        "multiedit",
        "write",
        "notebookread",
        "notebookedit",
    ];
    if !on_files.contains(&&*tool.to_lowercase()) {
        return None;
    }
    let path = ["file_path", "path", "notebook_path"]
        .iter()
        .map(|key| &input[key])
        .find(|value| !value.is_null())?;
    path.as_str().filter(|path| !path.is_empty())
}

/// A path as a step's card shows it: the last two folders, and the name.
pub fn short_path(path: &str) -> (String, String) {
    static WORKTREE: LazyLock<Regex> =
        LazyLock::new(|| shell::pattern(r"(?i)/\.fleetify-worktrees/[0-9a-f-]{8,}/"));
    static CLONE: LazyLock<Regex> =
        LazyLock::new(|| shell::pattern(r"/clones/[^/]+/[^/]+/[^/]+/([^\n]+)$"));
    let path = path.replace('\\', "/");
    let path = WORKTREE.replace(&path, "/");
    let path = CLONE
        .captures(&path)
        .and_then(|found| found.get(1))
        .map_or(&*path, |inside| inside.as_str());
    let mut parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let name = parts.pop().unwrap_or(path).to_owned();
    let cut = parts.len().saturating_sub(2);
    let start = if cut > 0 { "…/" } else { "" };
    let folder = match &parts[cut..] {
        [] => String::new(),
        folders => format!("{start}{}/", folders.join("/")),
    };
    (folder, name)
}

/// How long something took: "42s", "3m 5s".
pub fn duration(ms: i64) -> String {
    // JavaScript rounds a half up.
    let seconds = (ms + 500).div_euclid(1000);
    if seconds < 60 {
        return format!("{seconds}s");
    }
    match (seconds / 60, seconds % 60) {
        (minutes, 0) => format!("{minutes}m"),
        (minutes, seconds) => format!("{minutes}m {seconds}s"),
    }
}
