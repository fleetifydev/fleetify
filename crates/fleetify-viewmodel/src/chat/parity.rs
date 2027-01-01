//! The chats against what the web UI of Fleetify 0.4.0 and earlier did with the
//! same scripts: what its WebSocket client and its chat store made of each step
//! is recorded in `tests/fixtures/chat.json` (docs/TESTING.md).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use fleetify_client::protocol::{Answer, FleetTurn, Frame};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::board::Board;
use super::context::{Effect, Known};
use super::message::{Attachment, Image, Message};
use super::send::Outgoing;
use super::state::Chat;

const CHATS: &str = include_str!("../../tests/fixtures/chat.json");
/// 2026-12-20T12:00:00Z, when every script begins.
const START: i64 = 1_797_768_000_000;

#[derive(Deserialize)]
struct Script {
    name: String,
    sessions: Vec<Session>,
    servers: BTreeMap<String, Vec<Attachment>>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    title: String,
    project_path: String,
}

#[derive(Deserialize)]
struct Step {
    at: i64,
    /// Nobody looks: the web UI took a moment longer there.
    #[serde(default)]
    blink: bool,
    #[serde(flatten)]
    act: Map<String, Value>,
    #[serde(default)]
    is: BTreeMap<String, Map<String, Value>>,
    #[serde(default)]
    wrote: Vec<Value>,
}

#[derive(Deserialize)]
struct Message_ {
    session: String,
    text: String,
    #[serde(default)]
    images: Vec<Image>,
    fleet_turn: Option<FleetTurn>,
}

#[derive(Deserialize)]
struct Permission {
    session: String,
    id: String,
    approved: bool,
    always: bool,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Questions {
    session: String,
    id: String,
    answers: Option<Vec<Answer>>,
}

/// The chats, and what stands in for the world around them.
struct Player {
    board: Board,
    sessions: Vec<String>,
    /// What was asked of the backend and not answered yet.
    requests: VecDeque<(String, u64)>,
    statuses: HashMap<String, String>,
    enhanced: Vec<Value>,
    /// The commands the client hasn't written yet, and when each was given.
    wrote: VecDeque<(i64, Value)>,
    commands: Vec<String>,
    names: HashMap<String, String>,
}

impl Player {
    fn new(script: &Script) -> Self {
        let mut made = 0;
        let mut board = Board::new(Box::new(move || {
            made += 1;
            format!("made-{made}")
        }));
        let known = script.sessions.iter().map(|session| {
            let known = Known {
                title: session.title.clone(),
                project_path: session.project_path.clone(),
                has_agent_history: false,
            };
            (session.id.clone(), known)
        });
        board.know(known.collect(), START);
        for (id, servers) in &script.servers {
            board.attach(id, servers.clone());
        }
        Self {
            board,
            sessions: script.sessions.iter().map(|s| s.id.clone()).collect(),
            requests: VecDeque::new(),
            statuses: HashMap::new(),
            enhanced: Vec::new(),
            wrote: VecDeque::new(),
            commands: Vec::new(),
            names: HashMap::new(),
        }
    }

    /// Lets the time go on to `now`.
    fn until(&mut self, now: i64) {
        while let Some(due) = self.board.next_due().filter(|due| *due <= now) {
            self.board.tick(due);
            self.carry_out(due);
        }
    }

    fn carry_out(&mut self, now: i64) {
        for effect in self.board.effects() {
            match effect {
                Effect::Write(command) => {
                    let mut wrote = serde_json::to_value(&command).unwrap();
                    let fields = wrote.as_object_mut().unwrap();
                    fields.remove("command_id");
                    fields.remove("expires_at");
                    let ttl = i64::try_from(command.expires_at).unwrap() - now;
                    fields.insert("ttl".to_owned(), ttl.into());
                    self.wrote.push_back((now, clean(wrote)));
                    self.commands.push(command.command_id);
                }
                Effect::Fetch {
                    session_id, ask, ..
                } => self.requests.push_back((session_id, ask)),
                Effect::Status(id, status) => {
                    self.statuses.insert(id, status.to_owned());
                }
                Effect::Enhanced(id, draft) => self.enhanced.push(match draft {
                    Ok(draft) => json!({ "session": id, "ok": draft }),
                    Err(why) => json!({ "session": id, "failed": why.to_string() }),
                }),
                Effect::Follow(_)
                | Effect::FollowAfresh(_)
                | Effect::Unfollow(_)
                | Effect::Forget(_) => {}
            }
        }
    }

    fn act(&mut self, act: &Map<String, Value>, now: i64) {
        let Some((what, with)) = act.iter().next() else {
            return;
        };
        let with = self.found(with.clone());
        fn read<T: serde::de::DeserializeOwned>(value: Value) -> T {
            serde_json::from_value(value).unwrap()
        }
        match what.as_str() {
            "frame" => {
                let frame = Frame::parse(&with.to_string()).unwrap();
                let id = frame.session_id.unwrap();
                self.board.event(&id, frame.event, now);
            }
            "socket" if with == true => self.board.connected(),
            "socket" => self.board.disconnected(now),
            "rows" => {
                let Some((id, ask)) = self.requests.pop_front() else {
                    return;
                };
                let rows = read::<Option<Vec<_>>>(with).ok_or("no network".into());
                let stored = |row| Arc::new(Message::stored(row));
                let rows = rows.map(|rows| rows.into_iter().map(stored).collect());
                self.board.fetched(&id, ask, rows, now);
            }
            "show" => self.board.open(&read::<String>(with), now),
            "send" | "quiet" => {
                let sent: Message_ = read(with);
                let message = Outgoing {
                    text: sent.text,
                    images: sent.images,
                    fleet_turn: sent.fleet_turn,
                    quiet: what == "quiet",
                };
                self.board
                    .on(&sent.session, now, |chat, cx| chat.send(cx, message));
            }
            "stop" => self.board.on(&read::<String>(with), now, Chat::stop),
            "answer" => {
                let a: Permission = read(with);
                self.board.on(&a.session, now, |chat, cx| {
                    chat.answer_permission(cx, a.id, a.approved, a.always, a.message);
                });
            }
            "questions" => {
                let a: Questions = read(with);
                self.board.on(&a.session, now, |chat, cx| {
                    chat.answer_questions(cx, a.id, a.answers);
                });
            }
            "enhance" => {
                let id = with["session"].as_str().unwrap();
                let draft = with["draft"].as_str().unwrap();
                if let Err(why) = self.board.enhance(id, draft, now) {
                    let failed = json!({ "session": id, "failed": why.to_string() });
                    self.enhanced.push(failed);
                }
            }
            "signed_in" => {
                let provider = with["provider"].as_str().unwrap();
                self.board
                    .signed_in(provider, with["account"].as_str(), now);
            }
            "clear_done" => self.board.on(&read::<String>(with), now, |chat, _| {
                chat.clear_finished_subagents();
            }),
            "select" => {
                let id = with["session"].as_str().unwrap();
                self.board.on(id, now, |chat, _| {
                    chat.shown.subagent = with["id"].as_str().map(str::to_owned);
                });
            }
            other => panic!("a script can't {other}"),
        }
    }

    /// What there is to see of a session, as the fixture has it.
    fn look(&self, id: &str) -> Map<String, Value> {
        let empty = Chat::new(id);
        let shown = &self.board.chat(id).unwrap_or(&empty).shown;
        let glance = shown.glance();
        let subagents: Vec<Value> = shown
            .subagents
            .iter()
            .map(|subagent| {
                let mut value = json!(subagent);
                value["activeToolCalls"] = json!(pairs(&subagent.calls));
                value
            })
            .collect();
        let seen = json!({
            "messages": shown.messages,
            "turn": {
                "running": shown.turn.running,
                "ready": shown.turn.agent_ready,
                "since": shown.turn.since,
            },
            "answer": shown.answer,
            "thinking": shown.thinking,
            "calls": pairs(&shown.calls),
            "steps": shown.steps,
            "permission": shown.permission,
            "questions": shown.questions,
            "subagents": subagents,
            "subagent": shown.subagent,
            "compaction": shown.compaction,
            "container": shown.container,
            "models": shown.models,
            "commands": shown.commands,
            "draft": shown.draft.as_ref().map(|draft| json!({ "text": draft.text, "images": draft.images })),
            "status": self.statuses.get(id).map_or("idle", String::as_str),
            "glance": { "detail": glance.detail, "first_ask": glance.first_ask },
        });
        object(clean(seen))
    }

    /// What there is to see that belongs to no session of its own.
    fn look_around(&self) -> Map<String, Value> {
        let chats = self.sessions.iter().filter_map(|id| self.board.chat(id));
        let mut dispatches: Vec<_> = chats
            .flat_map(|chat| pairs(&chat.shown.dispatches))
            .collect();
        // The web UI lost these two.
        for dispatch in &mut dispatches {
            let fields = dispatch[1].as_object_mut().unwrap();
            fields.remove("phase");
            fields.remove("autoWoken");
        }
        object(clean(json!({
            "dispatches": dispatches,
            "enhanced": self.enhanced,
            "asks": self.requests.len(),
        })))
    }

    /// `value` with the commands a script names by their number.
    fn found(&self, value: Value) -> Value {
        strings(value, &mut |text| {
            let number = text.strip_prefix('@').and_then(|n| n.parse::<usize>().ok());
            let command = match number {
                Some(number) => self.commands.get(number - 1),
                None if text == "@last" => self.commands.last(),
                None => None,
            };
            match command {
                Some(id) => id.clone(),
                None => text,
            }
        })
    }

    /// `value` with the made-up IDs numbered as they appear.
    fn numbered(&mut self, value: Value) -> Value {
        let made = regex::Regex::new(r"made-\d+").unwrap();
        let (names, commands) = (&mut self.names, &self.commands);
        strings(value, &mut |text| {
            made.replace_all(&text, |found: &regex::Captures| {
                let id = found[0].to_owned();
                let messages = names.values().filter(|name| name.starts_with('~')).count();
                let command = commands.iter().position(|command| *command == id);
                names
                    .entry(id)
                    .or_insert_with(|| match command {
                        Some(at) => format!("@{}", at + 1),
                        None => format!("~{}", messages + 1),
                    })
                    .clone()
            })
            .into_owned()
        })
    }
}

fn pairs<T: serde::Serialize>(map: &indexmap::IndexMap<String, T>) -> Vec<Value> {
    map.iter().map(|(key, value)| json!([key, value])).collect()
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        other => panic!("{other} is no object"),
    }
}

/// Without what is null or false: both mean that it isn't there.
fn clean(value: Value) -> Value {
    match value {
        Value::Array(items) => items.into_iter().map(clean).collect(),
        Value::Object(fields) => fields
            .into_iter()
            .filter(|(_, value)| !value.is_null() && *value != false)
            .map(|(key, value)| (key, clean(value)))
            .collect(),
        // JavaScript has one kind of number.
        Value::Number(number) => json!(number.as_f64()),
        other => other,
    }
}

fn strings(value: Value, change: &mut impl FnMut(String) -> String) -> Value {
    match value {
        Value::String(text) => Value::String(change(text)),
        Value::Array(items) => {
            let mut list = Vec::new();
            for item in items {
                list.push(strings(item, change));
            }
            Value::Array(list)
        }
        Value::Object(fields) => {
            let mut map = Map::new();
            for (key, value) in fields {
                map.insert(key, strings(value, change));
            }
            Value::Object(map)
        }
        other => other,
    }
}

/// Brings `known` up to what a step made of it.
fn apply(known: &mut Map<String, Value>, is: &Map<String, Value>) {
    for (part, value) in is {
        let value = clean(value.clone());
        match (
            value.get("from").and_then(Value::as_f64),
            value.get("items"),
        ) {
            (Some(from), Some(Value::Array(items))) => {
                let list = known.entry(part.clone()).or_insert_with(|| json!([]));
                let list = list.as_array_mut().unwrap();
                list.truncate(from as usize);
                list.extend(items.iter().cloned());
            }
            _ if value.is_null() => {
                known.remove(part);
            }
            _ => {
                known.insert(part.clone(), value);
            }
        }
    }
}

#[test]
fn chats_go_as_in_the_react_ui() {
    let scripts: Vec<Script> = serde_json::from_str(CHATS).unwrap();
    let each = scripts.len().div_ceil(4).max(1);
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let mut parts = Vec::new();
        for part in scripts.chunks(each) {
            parts.push(scope.spawn(|| part.iter().filter_map(difference).collect::<Vec<_>>()));
        }
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap())
            .collect()
    });
    let (count, all) = (wrong.len(), scripts.len());
    assert!(wrong.is_empty(), "{count} of {all}:\n{}", wrong.join("\n"));
}

fn difference(script: &Script) -> Option<String> {
    let difference = play(script).err()?;
    Some(format!("\"{}\", {difference}", script.name))
}

/// Plays a script. Says where the first difference is, if there is one.
fn play(script: &Script) -> Result<(), String> {
    let mut player = Player::new(script);
    let mut expected: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for step in &script.steps {
        let now = START + step.at;
        player.until(now);
        player.act(&step.act, now);
        player.carry_out(now);
        player.until(now + 16);

        let place = |part: &str| format!("at {} ms ({}): {part}", step.at, json!(step.act));
        // The web UI held a command back until there was a socket. Here the
        // connection does.
        for ui in &step.wrote {
            let mut ui = clean(ui.clone());
            let Some((given, mut here)) = player.wrote.pop_front() else {
                return Err(place(&format!("wrote {ui}, and nothing here")));
            };
            if given < now {
                for wrote in [&mut ui, &mut here] {
                    wrote.as_object_mut().unwrap().remove("ttl");
                }
            }
            if ui != here {
                let part = place("wrote");
                return Err(format!("{part}\n    ui   {ui}\n    here {here}"));
            }
        }

        for (id, is) in &step.is {
            apply(expected.entry(id.clone()).or_default(), is);
        }
        if step.blink {
            continue;
        }
        let mut seen = Map::new();
        seen.insert(String::new(), Value::Object(player.look_around()));
        for id in script.sessions.iter().map(|session| &session.id) {
            seen.insert(id.clone(), Value::Object(player.look(id)));
        }
        let seen = player.numbered(Value::Object(seen));
        for (id, parts) in seen.as_object().unwrap() {
            let expected = expected.entry(id.clone()).or_default();
            let parts = parts.as_object().unwrap();
            for part in expected.keys().chain(parts.keys()) {
                let (ui, here) = (expected.get(part), parts.get(part));
                if ui != here {
                    let none = Value::Null;
                    let (ui, here) = (ui.unwrap_or(&none), here.unwrap_or(&none));
                    let part = place(&format!("{part} of {id}"));
                    return Err(format!("{part}\n    ui   {ui}\n    here {here}"));
                }
            }
        }
    }
    match player.wrote.pop_front() {
        Some((_, here)) => Err(format!("at the end: only here {here}")),
        None => Ok(()),
    }
}
