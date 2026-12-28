//! What goes on beside a chat (`workspace/panes/tasks-pane.tsx`): the agents
//! that its agent gave work to, the commands it left running, and the dev
//! servers that it started.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use fleetify_client::protocol::Session;
use regex::Regex;
use serde_json::Value;
use url::Url;

use super::browser::{host_of, DevServer};
use crate::chat::{Block, Message, Subagent, SubagentStatus};
use crate::clock;

/// How many of those that are done show at first, and how many more each time.
pub const SHOWN: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TaskKind {
    Agent,
    Command,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TaskState {
    Running,
    Done,
    Failed,
    Stopped,
    /// Nobody looked on as it ended.
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "SideTask"))]
pub struct Task {
    /// What no other of the session has.
    pub key: String,
    pub kind: TaskKind,
    pub state: TaskState,
    pub title: String,
    /// The line under that.
    pub about: String,
    /// What an agent that runs does right now, instead of that line. It is code.
    pub does: Option<String>,
    /// In Unix milliseconds, as is when it ended.
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// How long the agent says that it took, or 0.
    pub took: i64,
    /// What a command is.
    pub command: Option<String>,
    /// Where that writes to.
    pub output_file: Option<String>,
    /// What it wrote, or what an agent came to.
    pub said: Option<String>,
    /// The agent, where it is one.
    pub agent: Option<String>,
    /// Where a server answers, and the folder that it serves.
    pub address: Option<String>,
    pub folder: Option<String>,
}

impl Task {
    /// How it stands, where its line says so.
    pub fn word(&self) -> Option<&'static str> {
        match (self.state, self.kind) {
            (TaskState::Failed, _) => Some("Failed"),
            (TaskState::Stopped, TaskKind::Server) => Some("Not running"),
            (TaskState::Stopped, _) => Some("Stopped"),
            (TaskState::Running | TaskState::Done | TaskState::Ended, _) => None,
        }
    }

    /// How long it has gone on at `now`, or went on.
    pub fn time(&self, now: i64) -> Option<String> {
        let ran = |end: i64| self.started_at.map_or(0, |start| end - start);
        let ran = match (self.state, self.took) {
            (TaskState::Running, took) if self.started_at.is_some() => took.max(ran(now)),
            (TaskState::Running, _) => 0,
            (_, 0) => self.ended_at.map_or(0, ran),
            (_, took) => took,
        };
        (ran > 0).then(|| elapsed(ran))
    }

    /// Whether stopping the turn stops it.
    pub fn can_stop(&self) -> bool {
        self.state == TaskState::Running && self.kind != TaskKind::Server
    }
}

/// `48s`, `12m 05s`, `20h 21m 01s`, `1d 18h 39m`.
fn elapsed(milliseconds: i64) -> String {
    let all = milliseconds / 1000;
    let (days, hours) = (all / 86_400, all % 86_400 / 3600);
    let (minutes, seconds) = (all % 3600 / 60, all % 60);
    if days > 0 {
        format!("{days}d {hours}h {minutes}m")
    } else if hours > 0 {
        format!("{hours}h {minutes:02}m {seconds:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

/// The tasks of a session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "SideTasks"))]
pub struct Tasks {
    /// Servers first, then the newest.
    pub running: Vec<Task>,
    /// The one that ended last first.
    pub finished: Vec<Task>,
}

/// A shell command of the agent's.
struct Command {
    id: String,
    command: String,
    is_left_running: bool,
    /// Its turn still runs, and the agent may yet tell more of it.
    is_new: bool,
    at: Option<i64>,
    output: Option<String>,
    is_error: bool,
}

struct Server {
    address: String,
    port: u16,
    name: String,
    /// What it serves, where that isn't the folder of the session.
    folder: Option<String>,
}

/// What the messages of a chat say of its commands. It is only read again when
/// they change.
#[derive(Default)]
pub struct Heard {
    commands: Vec<Command>,
    /// The newest first.
    servers: Vec<Server>,
}

impl Heard {
    /// `answer` is what is written now, and becomes a message later. Only the
    /// number of its blocks matters: one that a tool gave comes whole.
    pub fn of(messages: &[Arc<Message>], answer: &[Arc<Block>]) -> Self {
        let written = messages.iter().flat_map(|message| {
            let blocks = message.content.iter();
            blocks.map(|block| (Some(&*message.timestamp), block))
        });
        let written = written.chain(answer.iter().map(|block| (None, &**block)));
        let mut commands: Vec<Command> = Vec::new();
        let mut places: HashMap<&str, usize> = HashMap::new();
        // Also of tools that aren't a shell.
        let mut lines: HashMap<&str, String> = HashMap::new();
        let mut servers: Vec<Server> = Vec::new();
        for (at, block) in written {
            match block {
                Block::ToolUse {
                    tool_id,
                    tool_name,
                    input,
                    ..
                } if !tool_id.is_empty() => {
                    let Some(command) = input["command"].as_str() else {
                        continue;
                    };
                    let line = first_line(command).chars().take(48).collect();
                    lines.insert(tool_id, line);
                    if is_shell(tool_name) {
                        let command = Command {
                            id: tool_id.clone(),
                            command: command.to_owned(),
                            is_left_running: input["run_in_background"] == true,
                            is_new: at.is_none(),
                            at: at.and_then(clock::parse),
                            output: None,
                            is_error: false,
                        };
                        match places.get(&**tool_id) {
                            Some(place) => commands[*place] = command,
                            None => {
                                places.insert(tool_id, commands.len());
                                commands.push(command);
                            }
                        }
                    }
                }
                Block::ToolResult {
                    tool_id,
                    output,
                    is_error,
                } => {
                    if let Some(place) = places.get(&**tool_id) {
                        commands[*place].output = Some(output.clone());
                        commands[*place].is_error = *is_error;
                    }
                    if let Some(port) = served(end_of(output, 4000)) {
                        let name = lines.get(&**tool_id).filter(|line| !line.is_empty());
                        let name = name.map_or("Started by the agent", |line| line);
                        servers.push(Server {
                            address: format!("http://localhost:{port}"),
                            port,
                            name: name.to_owned(),
                            folder: None,
                        });
                    }
                }
                _ => {}
            }
        }
        servers.reverse();
        let mut seen = HashSet::new();
        servers.retain(|server| seen.insert(server.port));
        Self { commands, servers }
    }

    /// Where its servers answer, if they do.
    pub fn ports(&self) -> Vec<u16> {
        let ports: BTreeSet<u16> = self.servers.iter().map(|server| server.port).collect();
        ports.into_iter().collect()
    }

    /// The servers, the newest first: where they answer, and what started them.
    pub fn servers(&self) -> impl Iterator<Item = (&str, &str)> {
        let servers = self.servers.iter();
        servers.map(|server| (&*server.address, &*server.name))
    }

    /// With all the servers of the session, in place of those that its agent
    /// started.
    pub fn with_servers(mut self, all: Vec<DevServer>) -> Self {
        let servers = all.into_iter().filter_map(|server| {
            let port = Url::parse(&server.address).ok()?.port_or_known_default()?;
            Some(Server {
                address: server.address,
                port,
                name: server.name,
                folder: server.folder,
            })
        });
        self.servers = servers.collect();
        self
    }
}

/// What the app itself knows of a session's tasks, for as long as it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Board {
    /// Those that the user cleared: the messages would bring them back.
    cleared: HashSet<String>,
    /// The ports that answer, with when that was first seen. `None` before that
    /// is known.
    up: Option<HashMap<u16, i64>>,
}

impl Board {
    pub fn clear(&mut self, finished: &[Task]) {
        self.cleared
            .extend(finished.iter().map(|task| task.key.clone()));
    }

    /// Something answers at these `ports` at `now`.
    pub fn hear(&mut self, ports: &[u16], now: i64) {
        let had = self.up.take().unwrap_or_default();
        let since = |port: &u16| (*port, had.get(port).copied().unwrap_or(now));
        self.up = Some(ports.iter().map(since).collect());
    }
}

/// The tasks of a session, which works in `folder`.
pub fn tasks(agents: &[Arc<Subagent>], heard: &Heard, folder: &str, board: &Board) -> Tasks {
    let mut all = Vec::new();
    let mut covered = HashSet::new();
    for agent in agents {
        let call = agent.tool_use_id.as_deref();
        covered.extend(call);
        let command = heard.commands.iter().find(|one| Some(&*one.id) == call);
        all.push(of_agent(agent, command));
    }
    // Those of turns that the app didn't look on at ended with their turn.
    let left = |one: &&Command| one.is_left_running && !one.is_new && !covered.contains(&*one.id);
    all.extend(heard.commands.iter().filter(left).map(of_command));
    all.extend(heard.servers.iter().map(|server| {
        let is_up = board.up.as_ref();
        let is_up = is_up.is_none_or(|up| up.contains_key(&server.port));
        let since = board.up.as_ref().and_then(|up| up.get(&server.port));
        Task {
            state: if is_up {
                TaskState::Running
            } else {
                TaskState::Stopped
            },
            about: host_of(&server.address),
            started_at: since.copied(),
            address: Some(server.address.clone()),
            folder: server
                .folder
                .clone()
                .or_else(|| Some(folder.to_owned()))
                .filter(|folder| !folder.is_empty()),
            ..empty(
                format!("s:{}", server.address),
                TaskKind::Server,
                &server.name,
            )
        }
    }));
    all.retain(|task| task.state == TaskState::Running || !board.cleared.contains(&task.key));
    let (mut running, mut finished): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|task| task.state == TaskState::Running);
    running.sort_by_key(|task| {
        let is_other = task.kind != TaskKind::Server;
        (is_other, -task.started_at.unwrap_or(0))
    });
    finished.sort_by_key(|task| -task.ended_at.or(task.started_at).unwrap_or(0));
    Tasks { running, finished }
}

fn empty(key: String, kind: TaskKind, title: &str) -> Task {
    Task {
        key,
        kind,
        state: TaskState::Running,
        title: title.to_owned(),
        about: String::new(),
        does: None,
        started_at: None,
        ended_at: None,
        took: 0,
        command: None,
        output_file: None,
        said: None,
        agent: None,
        address: None,
        folder: None,
    }
}

fn of_agent(agent: &Subagent, command: Option<&Command>) -> Task {
    let state = match agent.status {
        SubagentStatus::Running => TaskState::Running,
        SubagentStatus::Completed => TaskState::Done,
        SubagentStatus::Failed => TaskState::Failed,
        SubagentStatus::Stopped => TaskState::Stopped,
    };
    let key = format!("t:{}", agent.id);
    let summary = agent.summary.clone().filter(|summary| !summary.is_empty());
    if agent.kind.as_deref() == Some("local_bash") {
        let line = command.map_or("", |command| first_line(&command.command));
        let title = first_of([&*agent.description, line, "Command"]);
        // It has the same one once only the messages tell of it.
        let call = agent.tool_use_id.as_ref();
        let key = call.map_or(key, |call| format!("c:{call}"));
        let asked = command.map_or(&agent.description, |command| &command.command);
        return Task {
            state,
            about: "Background command".to_owned(),
            started_at: Some(agent.started_at),
            ended_at: agent.ended_at,
            command: Some(asked.clone()).filter(|command| !command.is_empty()),
            output_file: command.and_then(output_file),
            said: summary.filter(|summary| *summary != agent.description),
            ..empty(key, TaskKind::Command, title)
        };
    }
    let usual = if agent.kind.as_deref() == Some("local_workflow") {
        "Workflow"
    } else {
        "Agent"
    };
    let kind = agent.task_type.as_deref().unwrap_or_default();
    let mut about = vec![first_of([kind, usual]).to_owned()];
    let usage = &agent.usage;
    if usage.total_tokens > 0 {
        about.push(format!("{} tokens", tokens(usage.total_tokens)));
    }
    if usage.tool_uses > 0 {
        let s = if usage.tool_uses == 1 { "" } else { "s" };
        about.push(format!("{} tool use{s}", usage.tool_uses));
    }
    let is_running = state == TaskState::Running;
    Task {
        state,
        about: about.join(" · "),
        does: is_running.then(|| does(agent)).flatten(),
        started_at: Some(agent.started_at),
        ended_at: agent.ended_at,
        took: i64::try_from(usage.duration_ms).unwrap_or(0),
        said: summary
            .filter(|_| !is_running)
            .map(|summary| summary.trim().to_owned())
            .filter(|summary| !summary.is_empty()),
        agent: Some(agent.id.clone()),
        ..empty(
            key,
            TaskKind::Agent,
            first_of([&*agent.description, "Agent"]),
        )
    }
}

fn of_command(command: &Command) -> Task {
    let title = first_of([first_line(&command.command), "Command"]);
    Task {
        state: if command.is_error {
            TaskState::Failed
        } else {
            TaskState::Ended
        },
        about: "Background command".to_owned(),
        started_at: command.at,
        command: Some(command.command.clone()),
        output_file: output_file(command),
        ..empty(format!("c:{}", command.id), TaskKind::Command, title)
    }
}

/// What an agent that runs does right now.
fn does(agent: &Subagent) -> Option<String> {
    let call = agent.calls.values().next();
    let doing = call.and_then(|call| peek(&call.name, &call.input));
    let last = agent.last_tool_name.as_ref();
    doing.or_else(|| Some(format!("Running {}", last.filter(|name| !name.is_empty())?)))
}

/// What a tool works on: the command, the file, the pattern.
fn peek(name: &str, input: &Value) -> Option<String> {
    let text = |names: [&str; 2]| {
        let given = names.into_iter().find_map(|name| match &input[name] {
            Value::Null => None,
            Value::String(text) => Some(text.trim().to_owned()),
            other => Some(other.to_string()),
        });
        given.filter(|text| !text.is_empty())
    };
    let cut = |text: &str| text.chars().take(120).collect::<String>();
    let known = match &*name.to_lowercase() {
        "bash" | "shell" => text(["command", "command"]).map(|text| cut(first_line(&text))),
        "edit" | "write" | "multiedit" | "read" => text(["file_path", "path"]).map(|path| {
            let mut parts = path.rsplit('/').filter(|part| !part.is_empty());
            match (parts.next(), parts.next()) {
                (Some(file), Some(folder)) => format!("{folder}/{file}"),
                (Some(file), None) => file.to_owned(),
                (None, _) => path,
            }
        }),
        "grep" | "glob" => text(["pattern", "query"]),
        "webfetch" | "websearch" => text(["url", "query"]),
        _ => None,
    };
    known.or_else(|| {
        let texts = input.as_object()?.values().filter_map(Value::as_str);
        let first = texts.map(str::trim).find(|text| !text.is_empty());
        first.map(cut)
    })
}

fn is_shell(tool: &str) -> bool {
    const SHELLS: [&str; 5] = [
        "bash",
        "shell",
        "run_shell_command",
        "execute",
        "exec_command",
    ];
    SHELLS.iter().any(|shell| shell.eq_ignore_ascii_case(tool))
}

/// Where the agent says that a command it left running writes to.
fn output_file(command: &Command) -> Option<String> {
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        let file = Regex::new(r"Output is being written to:\s*(\S+?\.output)\b");
        file.expect("a constant pattern is valid")
    });
    let found = FILE.captures(command.output.as_deref()?)?;
    Some(found[1].to_owned())
}

/// The port of the last address of this computer in what a program printed.
pub(super) fn served(printed: &str) -> Option<u16> {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        let address = r"https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]):(\d{2,5})\b";
        Regex::new(address).expect("a constant pattern is valid")
    });
    let plain = plain(printed);
    let ports = ADDRESS.captures_iter(&plain);
    let ports = ports.filter_map(|found| found[1].parse().ok());
    ports.filter(|port| *port > 0).last()
}

/// What a program printed, without what colours it and moves the cursor.
pub fn plain(printed: &str) -> String {
    static CODES: LazyLock<Regex> = LazyLock::new(|| {
        let codes = r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)";
        Regex::new(codes).expect("a constant pattern is valid")
    });
    let plain = CODES.replace_all(printed, "");
    plain
        .replace("\r\n", "\n")
        .replace('\r', "")
        .trim_end()
        .to_owned()
}

/// The last `most` bytes, from the start of a letter.
fn end_of(text: &str, most: usize) -> &str {
    let mut from = text.len().saturating_sub(most);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

fn first_line(text: &str) -> &str {
    text.trim().lines().next().unwrap_or_default()
}

/// The first that says something.
fn first_of<const N: usize>(texts: [&str; N]) -> &str {
    texts
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("")
}

/// `980`, `12.3k`.
fn tokens(count: u64) -> String {
    if count < 1000 {
        count.to_string()
    } else {
        format!("{:.1}k", count as f64 / 1000.0)
    }
}

/// The folder that a session works in.
pub fn folder_of(session: &Session) -> &str {
    let worktree = session.worktree_path.as_deref();
    let worktree = worktree.filter(|path| !path.is_empty());
    worktree.unwrap_or(&session.project_path)
}

/// What stands in the place of a command's output that has nothing in it.
/// `is_read`: that is known already.
pub fn nothing(is_read: bool, is_running: bool) -> &'static str {
    match (is_read, is_running) {
        (false, _) => "Reading output…",
        (true, true) => "No output yet",
        (true, false) => "No output",
    }
}
