//! What Fleet's panel says of the sessions: their figures, what calls for the
//! user, what the routers do, and what each of them did
//! (`dashboard/fleet-panel`).

pub mod ask;
pub mod memory;
pub mod read;

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use fleetify_client::protocol::{
    Activity, FleetSnapshot, FleetSnapshotSession, LastDeed, RoutingSummary, Session,
    SessionDetail, Todo,
};
use indexmap::IndexMap;
use regex::Regex;

use super::turn::{elsewhere, is_elsewhere, is_in_roster};
use crate::sessions::list::folder_name;
use crate::steps::without_wrapper;
use crate::tool_names::{humanized, server_tool};
use crate::{clock, js};

/// A session that nothing happened in for this long is offered to be archived.
const UNTOUCHED: i64 = 24 * 60 * 60_000;
/// Between two deeds further apart than this, the agent didn't work.
const PAUSE: i64 = 15 * 60_000;
const MOST_REMARKS: usize = 4;
const MOST_NEWS: usize = 10;
/// How many sessions Fleet is told of with a question.
const MOST_TOLD: usize = 30;

/// How wide it is at first, how wide at least, and what it leaves the page
/// beside it.
const WIDTH: f32 = 580.0;
const LEAST: f32 = 280.0;
const LEAVES: f32 = 360.0 + 24.0;

/// How wide it is in a window `whole` px wide with a sidebar of `sidebar` px,
/// when it is to be `wanted` px wide. The page beside it keeps some room too.
pub fn width(wanted: Option<f32>, whole: f32, sidebar: f32) -> f32 {
    let widest = (whole - sidebar - LEAVES).max(LEAST);
    wanted.unwrap_or(WIDTH).clamp(LEAST, widest)
}

/// Asks the user whether to stop so many sessions.
pub fn asks_to_stop(count: usize) -> String {
    format!("Stop {}?", counted(count, "running session"))
}

/// The same about archiving those that nobody touched for a day.
pub fn asks_to_archive(count: usize) -> String {
    format!("Archive {} idle 24h+?", sessions(count))
}

/// What was read of the sessions, by their IDs, and of the routers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ledger {
    pub details: HashMap<String, SessionDetail>,
    /// Newest first.
    pub deeds: HashMap<String, Vec<Activity>>,
    pub routing: Option<RoutingSummary>,
}

/// The sessions of the panel, and what is known of them.
#[derive(Clone, Copy)]
pub struct Panel<'a> {
    /// Unix milliseconds.
    pub now: i64,
    /// All but the archived ones and those without a task yet.
    pub sessions: &'a [&'a Session],
    pub ledger: &'a Ledger,
    /// Fleet's own session.
    pub fleet: Option<&'a str>,
}

/// How a session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Starting,
    Running,
    /// For the user.
    Waiting,
    Failed,
    Idle,
}

/// How a session stands, and the word for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub standing: Standing,
    pub word: &'static str,
}

impl State {
    /// While it is open in another app, what it does there: its own status
    /// only says whether this app runs a turn on it.
    pub fn of(session: &Session) -> Self {
        let (standing, word) = if is_elsewhere(session) {
            match session.external_state.as_deref() {
                Some("working") => (Standing::Running, "WORKING"),
                Some("needs_you") => (Standing::Waiting, "WAITING"),
                _ => (Standing::Idle, "IDLE"),
            }
        } else {
            match &*session.status {
                "waiting" => (Standing::Waiting, "WAITING"),
                "error" => (Standing::Failed, "ERROR"),
                "running" => (Standing::Running, "RUNNING"),
                "starting" => (Standing::Starting, "RUNNING"),
                _ => (Standing::Idle, "IDLE"),
            }
        };
        Self { standing, word }
    }

    pub fn is_active(self) -> bool {
        matches!(self.standing, Standing::Running | Standing::Starting)
    }
}

/// Whether this app runs a turn on it, which it can stop.
pub fn is_running(session: &Session) -> bool {
    matches!(&*session.status, "running" | "starting")
}

/// The figures at the panel's top. Every agent is active, idle, or waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figures {
    pub agents: usize,
    pub active: usize,
    pub idle: usize,
    /// Those that wait for the user in another app.
    pub pending: usize,
    pub spent: String,
    pub tokens: String,
}

/// Something the user may want to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remark {
    pub about: About,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Sessions that nobody touched for a day.
    Untouched,
    /// Sessions that wait for the user, and the first of them.
    Waiting(String),
    /// Sessions that work in one folder.
    Shared,
}

/// A line of what the routers do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterLine {
    pub label: &'static str,
    pub text: String,
    /// The router's own pick failed, and the model is another.
    pub fell_back: bool,
}

/// Where a session is open, or came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Terminal,
    Background,
}

/// A session in the panel's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub tool: String,
    pub state: State,
    pub place: Option<Place>,
    pub cost: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub messages: u64,
    pub ago: String,
}

/// What kind of thing an agent did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Edit,
    Read,
    Command,
    Fetch,
    Error,
    Question,
    /// On an attached server.
    Server,
    Other,
}

impl Deed {
    fn of(deed: &Activity) -> Self {
        if server_tool(deed.tool()).is_some() {
            return Self::Server;
        }
        match deed.kind.as_str() {
            "file_edit" => Self::Edit,
            "file_read" => Self::Read,
            "command" => Self::Command,
            "web_fetch" => Self::Fetch,
            "error" => Self::Error,
            _ if is_question(bare(deed.tool())) => Self::Question,
            _ => Self::Other,
        }
    }
}

/// Something that happened lately in one of the sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    pub id: String,
    pub ago: String,
    pub title: String,
    pub verb: String,
    pub what: String,
    pub failed: bool,
    pub is_command: bool,
}

/// Everything the panel says of one session.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub row: Row,
    /// Its project, its model and so on, in one line.
    pub facts: String,
    /// Its agent and model are picked for it.
    pub is_auto: bool,
    /// What it may do and how it is set, each with its name.
    pub limits: Vec<(&'static str, String)>,
    pub spent: Option<Spent>,
    pub branch: Option<Branch>,
    pub tasks: Vec<Task>,
    pub calls: Option<Calls>,
    pub files: Vec<FileUse>,
    /// What was kept in its memory: a title, which may be empty, and a text.
    pub notes: Vec<(String, String)>,
    pub log: Vec<LogLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spent {
    /// With its budget, if it has one.
    pub cost: String,
    /// The share of its budget that is spent.
    pub of_budget: Option<f32>,
    pub input: String,
    pub output: String,
    /// The share of what it read that came from the cache, in percent.
    pub cached: u32,
    /// How many tokens those are, unless none.
    pub reused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// Its agent can go on with the conversation.
    pub resumable: bool,
}

/// One of the tasks that an agent works through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub text: String,
    pub is_done: bool,
    /// The agent is at it.
    pub is_on: bool,
}

/// How often it called its tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calls {
    pub all: u64,
    pub read: u64,
    pub edit: u64,
    pub shell: u64,
    pub web: u64,
}

/// A file it edited, or only read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileUse {
    pub path: String,
    pub used: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub id: String,
    /// Unix milliseconds.
    pub at: Option<i64>,
    pub deed: Deed,
    pub text: String,
    /// What came out of it. Empty when nothing did.
    pub output: String,
}

impl<'a> Panel<'a> {
    pub fn figures(&self) -> Figures {
        let states: Vec<_> = self.sessions.iter().map(|one| State::of(one)).collect();
        let active = states.iter().filter(|state| state.is_active()).count();
        let waits = |session: &&&Session| {
            is_elsewhere(session) && State::of(session).standing == Standing::Waiting
        };
        let pending = self.sessions.iter().filter(waits).count();
        let details = self.ledger.details.values();
        Figures {
            agents: states.len(),
            active,
            idle: states.len() - active - pending,
            pending,
            spent: money(self.sessions.iter().map(|one| self.cost(one)).sum()),
            tokens: tokens(details.map(|detail| detail.tokens.total()).sum()),
        }
    }

    /// The sessions whose turns this app can stop.
    pub fn running(&self) -> Vec<String> {
        self.ids(is_running)
    }

    /// The idle sessions that nobody touched for a day, to be archived. Fleet's
    /// own is none of them: its chat would be gone.
    pub fn untouched(&self) -> Vec<String> {
        self.ids(|session| {
            State::of(session).standing == Standing::Idle
                && self.fleet != Some(session.id.as_str())
                && touched(session).is_some_and(|at| self.now - at > UNTOUCHED)
        })
    }

    fn ids(&self, which: impl Fn(&Session) -> bool) -> Vec<String> {
        let which = self.sessions.iter().filter(|session| which(session));
        which.map(|session| session.id.clone()).collect()
    }

    pub fn remarks(&self) -> Vec<Remark> {
        let mut remarks = Vec::new();
        let untouched = self.untouched().len();
        if untouched >= 2 {
            remarks.push(Remark {
                about: About::Untouched,
                text: format!("{untouched} sessions untouched 24h+ · consider archiving"),
            });
        }
        let waiting = self.ids(|session| session.status == "waiting");
        if let Some(first) = waiting.first() {
            remarks.push(Remark {
                about: About::Waiting(first.clone()),
                text: format!("{} waiting on permission", sessions(waiting.len())),
            });
        }
        let mut folders: IndexMap<&str, usize> = IndexMap::new();
        for session in self.sessions {
            if !session.project_path.is_empty() {
                *folders.entry(&session.project_path).or_default() += 1;
            }
        }
        let shared = folders.into_iter().filter(|(_, count)| *count >= 2);
        remarks.extend(shared.map(|(folder, count)| Remark {
            about: About::Shared,
            text: format!(
                "{count} sessions on the same project ({}) — work could overlap",
                folder_name(folder)
            ),
        }));
        remarks.truncate(MOST_REMARKS);
        remarks
    }

    /// What the routers do. Empty while they are off and picked nothing.
    pub fn router(&self) -> Vec<RouterLine> {
        let line = |label, text| RouterLine {
            label,
            text,
            fell_back: false,
        };
        let is_auto = |session: &&&Session| {
            session.tool == "auto" || session.model_name.as_deref() == Some("auto")
        };
        let auto: Vec<_> = self.sessions.iter().filter(is_auto).collect();
        let routing = self.ledger.routing.as_ref();
        let on = routing.filter(|routing| routing.enabled);
        let totals = routing.map(|routing| routing.totals_24h);
        let totals = totals.filter(|totals| totals.decisions > 0);
        let mut lines = Vec::new();
        if let Some(routing) = on {
            let gateway = &routing.active_proxy_gateway;
            let mut text = format!("{} · active", routing.active_decision_router.display_name);
            if gateway.is_gateway() {
                text.push_str(&format!(" · via {}", gateway.display_name));
            }
            lines.push(line("Router", text));
        }
        if !auto.is_empty() {
            lines.push(line("Auto", sessions(auto.len())));
        }
        let last = routing.and_then(|its| its.last_decision.as_ref());
        if let Some(last) = last {
            let ago = match clock::ago(self.now - last.ts.saturating_mul(1000)) {
                now if now == "now" => "just now".to_owned(),
                ago => format!("{ago} ago"),
            };
            lines.push(RouterLine {
                label: "Last route",
                text: format!("{} · {} · {ago}", last.model, last.source),
                fell_back: last.fallback_used,
            });
        } else if on.is_some() {
            lines.push(line("Last route", "no routing yet".to_owned()));
        }
        if let Some(totals) = totals {
            lines.push(line(
                "Today",
                format!(
                    "{} decisions · {} fallbacks · avg {} ms",
                    totals.decisions, totals.fallbacks, totals.avg_latency_ms
                ),
            ));
        }
        let routed = routing.into_iter();
        let routed = routed.flat_map(|routing| routing.routed_session_ids.iter());
        let auto = auto.iter().map(|session| session.id.as_str());
        let routed: HashSet<&str> = routed.map(String::as_str).chain(auto).collect();
        if !lines.is_empty() && !routed.is_empty() {
            let spent: f64 = routed.iter().map(|id| self.cost_of(id)).sum();
            let worked = routed.iter().filter_map(|id| worked(self.deeds(id)));
            let worked = worked.reduce(|sum, more| sum + more);
            let text = format!("${spent:.2} · {} working", duration(worked));
            lines.push(line("Spend", text));
        }
        lines
    }

    /// The sessions, those that wait first and then those that work.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<_> = self.sessions.iter().collect();
        rows.sort_by_key(|session| match &*session.status {
            "waiting" => 0,
            "running" | "starting" => 1,
            _ => 2,
        });
        rows.into_iter().map(|session| self.row(session)).collect()
    }

    fn row(&self, session: &Session) -> Row {
        let detail = self.ledger.details.get(&session.id);
        let model = detail.and_then(|detail| detail.model.as_deref());
        let model = model.or(session.model_name.as_deref());
        let place = match session.external_where.as_deref() {
            Some("terminal") => Some(Place::Terminal),
            Some("background") => Some(Place::Background),
            _ if session.origin.as_deref() == Some("claude-bg") => Some(Place::Background),
            _ => None,
        };
        let title = match &*session.title {
            "" => "Untitled",
            title => title,
        };
        Row {
            id: session.id.clone(),
            title: title.to_owned(),
            tool: session.tool.clone(),
            state: State::of(session),
            place,
            cost: money(self.cost(session)),
            project: project_of(session).map(str::to_owned),
            model: model.and_then(model_name),
            messages: detail.map_or(0, |detail| detail.message_count),
            ago: touched(session).map_or_else(String::new, |at| ago(self.now - at)),
        }
    }

    /// What happened last in all of them. `server_name` names the server that
    /// a session's tools call by its slug.
    pub fn news(&self, server_name: impl Fn(&str, &str) -> String) -> Vec<News> {
        let of = |session: &&'a &Session| {
            let deeds = self.ledger.deeds.get(&session.id);
            let deeds = deeds.map_or(&[][..], Vec::as_slice).iter();
            let session: &Session = session;
            deeds.map(move |deed| (session, deed)).collect::<Vec<_>>()
        };
        let mut all: Vec<_> = self.sessions.iter().flat_map(|one| of(&one)).collect();
        all.sort_by_key(|(_, deed)| Reverse(deed.ts.as_str()));
        all.truncate(MOST_NEWS);
        let news = all.into_iter().map(|(session, deed)| {
            let (verb, what) = said(deed, |slug| server_name(&session.id, slug));
            News {
                id: deed.id.clone(),
                ago: clock::parse(&deed.ts).map_or_else(String::new, |at| ago(self.now - at)),
                title: session.title.clone(),
                is_command: verb == "Run",
                verb,
                what,
                failed: deed.kind == "error",
            }
        });
        news.collect()
    }

    /// Everything about the session `id`.
    pub fn page(&self, id: &str, server_name: impl Fn(&str) -> String) -> Option<Page> {
        let session = self.sessions.iter().find(|session| session.id == id)?;
        let row = self.row(session);
        let detail = self.ledger.details.get(id);
        let cost = self.cost(session);
        let deeds = self.deeds(id);
        let messages = (row.messages > 0).then(|| format!("{} msg", row.messages));
        let facts = [
            row.project.clone(),
            row.model.clone(),
            messages,
            (cost > 0.0).then(|| money(cost)),
            Some(row.ago.clone()).filter(|ago| !ago.is_empty()),
        ];
        let facts: Vec<_> = facts.into_iter().flatten().collect();
        let or = |text: &str, other: &str| match text {
            "" => other.to_owned(),
            text => text.to_owned(),
        };
        let mut limits = vec![
            ("perm", or(&session.permission_mode, "default")),
            (
                "sandbox",
                or(session.sandbox.as_deref().unwrap_or_default(), "native"),
            ),
        ];
        let effort = session.effort.clone().filter(|effort| !effort.is_empty());
        limits.extend(effort.map(|effort| ("effort", effort)));
        limits.push(("worked", duration(worked(deeds))));
        let branch = session.worktree_branch.as_deref();
        let branch = branch.filter(|name| session.use_worktree && !name.is_empty());
        let resumable = session.claude_session_id.as_deref();
        let notes = detail.into_iter().flat_map(|detail| &detail.memory_items);
        let notes = notes.filter(|note| !note.content.is_empty());
        let log = deeds.iter().filter(|deed| deed.kind != "todo");
        Some(Page {
            facts: facts.join(" · "),
            is_auto: session.tool == "auto",
            limits,
            spent: detail.and_then(|detail| spent(detail, session, cost)),
            branch: branch.map(|name| Branch {
                name: name.to_owned(),
                resumable: resumable.is_some_and(|id| !id.is_empty()),
            }),
            tasks: detail.map_or_else(Vec::new, tasks),
            calls: detail.and_then(calls),
            files: files(deeds),
            notes: notes
                .map(|note| (note.title.clone(), note.content.clone()))
                .collect(),
            log: log.map(|deed| logged(deed, &server_name)).collect(),
            row,
        })
    }

    /// What Fleet is told of the sessions with a question. `sees_elsewhere`
    /// is whether it may know of those that are open in other apps.
    pub fn snapshot(&self, sees_elsewhere: bool) -> FleetSnapshot {
        let roster: Vec<_> = self
            .sessions
            .iter()
            .filter(|session| is_in_roster(session))
            .collect();
        let spend: f64 = roster.iter().map(|session| self.cost(session)).sum();
        let told = roster.iter().take(MOST_TOLD).map(|session| {
            let last = self.deeds(&session.id).first();
            FleetSnapshotSession {
                title: session.title.clone(),
                state: if is_running(session) {
                    "running".to_owned()
                } else {
                    session.status.clone()
                },
                fleet: "idle".to_owned(),
                project: project_of(session).unwrap_or("—").to_owned(),
                spend: money(self.cost(session)),
                last: last.map(|deed| LastDeed {
                    what: in_short(deed),
                    ago: clock::parse(&deed.ts).map_or_else(String::new, |at| ago(self.now - at)),
                }),
                fleet_last_action: None,
            }
        });
        let away = self.sessions.iter().filter(|one| is_elsewhere(one));
        FleetSnapshot {
            agents: roster.len(),
            active: roster.iter().filter(|one| is_running(one)).count(),
            pending: 0,
            spend: (spend > 0.0).then(|| money(spend)),
            sessions: told.collect(),
            decisions: Vec::new(),
            elsewhere: away
                .filter(|_| sees_elsewhere)
                .take(MOST_TOLD)
                .map(|session| elsewhere(session))
                .collect(),
        }
    }

    fn deeds(&self, id: &str) -> &'a [Activity] {
        self.ledger.deeds.get(id).map_or(&[], Vec::as_slice)
    }

    fn cost(&self, session: &Session) -> f64 {
        let detail = self.ledger.details.get(&session.id);
        detail.map_or(session.budget_used, |detail| detail.total_cost_usd)
    }

    fn cost_of(&self, id: &str) -> f64 {
        match self.sessions.iter().find(|session| session.id == id) {
            Some(session) => self.cost(session),
            None => {
                let detail = self.ledger.details.get(id);
                detail.map_or(0.0, |detail| detail.total_cost_usd)
            }
        }
    }
}

fn spent(detail: &SessionDetail, session: &Session, cost: f64) -> Option<Spent> {
    let tokens_used = &detail.tokens;
    if tokens_used.input + tokens_used.output == 0 {
        return None;
    }
    let budget = session.budget_limit.filter(|budget| *budget > 0.0);
    let read = tokens_used.input + tokens_used.cache_read;
    let cached = tokens_used.cache_read as f64 / read.max(1) as f64;
    Some(Spent {
        cost: match budget {
            Some(budget) => format!("{} / {}", money(cost), money(budget)),
            None => money(cost),
        },
        of_budget: budget.map(|budget| (cost / budget).clamp(0.0, 1.0) as f32),
        input: tokens(tokens_used.input),
        output: tokens(tokens_used.output),
        cached: (cached * 100.0).round() as u32,
        reused: (tokens_used.cache_read > 0).then(|| tokens(tokens_used.cache_read)),
    })
}

fn tasks(detail: &SessionDetail) -> Vec<Task> {
    let of = |todo: &Todo| {
        let is_on = todo.status == "in_progress";
        let text = match &todo.active_form {
            Some(active) if is_on && !active.is_empty() => active,
            _ => &todo.content,
        };
        Task {
            text: text.clone(),
            is_done: todo.status == "completed",
            is_on,
        }
    };
    detail.todos.iter().map(of).collect()
}

fn calls(detail: &SessionDetail) -> Option<Calls> {
    let all = detail.tools.values().sum();
    let of = |tools: &[&str]| {
        let counts = tools.iter().filter_map(|tool| detail.tools.get(*tool));
        counts.sum()
    };
    (all > 0).then(|| Calls {
        all,
        read: of(&["Read"]),
        edit: of(&["Edit", "Write", "MultiEdit"]),
        shell: of(&["Bash"]),
        web: of(&["WebFetch", "WebSearch", "fetch_url"]),
    })
}

/// The files among the `deeds`, the last used first.
fn files(deeds: &[Activity]) -> Vec<FileUse> {
    let mut files: IndexMap<&str, (usize, usize)> = IndexMap::new();
    for deed in deeds {
        let is_edit = deed.kind == "file_edit";
        let path = js::trim(&deed.summary);
        if path.is_empty() || !(is_edit || deed.kind == "file_read") {
            continue;
        }
        let (edits, reads) = files.entry(path).or_default();
        *(if is_edit { edits } else { reads }) += 1;
    }
    let used = |(path, (edits, reads)): (&str, (usize, usize))| FileUse {
        path: path.to_owned(),
        used: match edits {
            0 => counted(reads, "read"),
            edits => counted(edits, "edit"),
        },
    };
    files.into_iter().map(used).collect()
}

fn logged(deed: &Activity, server_name: impl Fn(&str) -> String) -> LogLine {
    LogLine {
        id: deed.id.clone(),
        at: clock::parse(&deed.ts),
        deed: Deed::of(deed),
        text: log_text(deed, server_name),
        output: js::trim(deed.output()).to_owned(),
    }
}

fn log_text(deed: &Activity, server_name: impl Fn(&str) -> String) -> String {
    let tool = bare(deed.tool());
    if is_question(tool) {
        return ASKED.to_owned();
    }
    let clean = |text: &str| {
        static NOISE: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"(?i)select:|mcp__[a-z0-9_]+?__"));
        js::trim(&NOISE.replace_all(text, "")).to_owned()
    };
    let texts = [clean(&in_short(deed)), clean(&deed.summary)];
    let text = texts.into_iter().find(|text| !text.is_empty());
    let text = text.unwrap_or_else(|| deed.kind.clone());
    if server_tool(deed.tool()).is_none() {
        return text;
    }
    let server = humanized(deed.tool(), server_name);
    // The summary may be just the tool's name again.
    if text == tool || text == deed.tool() {
        server
    } else {
        format!("{server} {text}")
    }
}

/// What a deed is called in the news, and what it was done to.
fn said(deed: &Activity, server_name: impl Fn(&str) -> String) -> (String, String) {
    let tool = bare(deed.tool());
    let verb = match deed.kind.as_str() {
        _ if server_tool(deed.tool()).is_some() => humanized(deed.tool(), server_name),
        "file_edit" => "Edit".to_owned(),
        "file_read" => "Read".to_owned(),
        "command" => "Run".to_owned(),
        "web_fetch" => "Fetch".to_owned(),
        "error" => "Error".to_owned(),
        _ if is_question(tool) => "Ask".to_owned(),
        _ if tool == "ToolSearch" => "Search".to_owned(),
        _ if tool.is_empty() => "Tool".to_owned(),
        _ => tool.to_owned(),
    };
    let what = match deed.kind.as_str() {
        "error" if !tool.is_empty() => format!("{tool} failed"),
        "error" if deed.summary.is_empty() => "failed".to_owned(),
        "error" => deed.summary.clone(),
        _ if is_question(tool) => ASKED.to_owned(),
        _ => Some(in_short(deed))
            .filter(|what| what != deed.tool())
            .unwrap_or_default(),
    };
    (verb, what)
}

const ASKED: &str = "asked you a question";

fn is_question(tool: &str) -> bool {
    matches!(tool, "ask_user" | "AskUserQuestion")
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("the pattern is well formed")
}

/// A tool's name without its server's.
fn bare(tool: &str) -> &str {
    static SERVER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?i)mcp__[a-z0-9_]+?__"));
    SERVER
        .find(tool)
        .map_or(tool, |server| &tool[server.end()..])
}

/// A file by its name and folder, a command without the shell around it, or
/// what the deed says of itself.
fn in_short(deed: &Activity) -> String {
    static FILE: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Za-z0-9_\-./]+\.(?-u:\w)+"));
    let summary = &*deed.summary;
    let short = match deed.kind.as_str() {
        "file_edit" | "file_read" => match FILE.find(summary) {
            Some(path) => {
                let parts = path.as_str().rsplit('/').filter(|part| !part.is_empty());
                let mut last: Vec<_> = parts.take(2).collect();
                last.reverse();
                return last.join("/");
            }
            None => js::head(summary, 80),
        },
        "command" => js::head(without_wrapper(summary), 60),
        _ if deed.tool() == "Bash" => js::head(without_wrapper(summary), 60),
        _ => js::head(summary, 80),
    };
    short.to_owned()
}

/// How long the agent was at it, as far as its `deeds` tell. `None` when they
/// don't.
fn worked(deeds: &[Activity]) -> Option<i64> {
    let mut times: Vec<_> = deeds
        .iter()
        .filter_map(|deed| clock::parse(&deed.ts))
        .collect();
    if times.len() < 2 {
        return None;
    }
    times.sort_unstable();
    let gaps = times.windows(2).map(|pair| pair[1] - pair[0]);
    Some(gaps.filter(|gap| *gap <= PAUSE).sum())
}

/// "—", "<1m", "9m", "2h 7m", "3h".
fn duration(worked: Option<i64>) -> String {
    let Some(worked) = worked else {
        return "—".to_owned();
    };
    let minutes = worked / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "<1m".to_owned(),
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// How long ago something was: "now", "42s", "4m", "3h", "12d".
fn ago(elapsed: i64) -> String {
    match elapsed / 1000 {
        seconds @ 1..60 => format!("{seconds}s"),
        _ => clock::ago(elapsed),
    }
}

/// When it was last used.
fn touched(session: &Session) -> Option<i64> {
    let at = session.last_accessed.as_ref();
    clock::parse(at.unwrap_or(&session.created_at))
}

fn project_of(session: &Session) -> Option<&str> {
    let folder = &*session.project_path;
    (!folder.is_empty()).then(|| folder_name(folder))
}

fn model_name(model: &str) -> Option<String> {
    const FAMILIES: [(&str, &str); 5] = [
        ("opus", "Opus"),
        ("sonnet", "Sonnet"),
        ("haiku", "Haiku"),
        ("gpt-5", "GPT-5"),
        ("gpt-4", "GPT-4"),
    ];
    let family = FAMILIES.iter().find(|(id, _)| model.contains(id));
    let name = family.map_or_else(|| js::head(model, 16), |(_, name)| name);
    (!name.is_empty()).then(|| name.to_owned())
}

fn money(amount: f64) -> String {
    if amount <= 0.0 {
        "$0".to_owned()
    } else if amount < 0.01 {
        "<$0.01".to_owned()
    } else {
        format!("${amount:.2}")
    }
}

/// "980", "1.2k", "12k", "1.2M".
fn tokens(count: u64) -> String {
    let count_of = |unit: f64| count as f64 / unit;
    match count {
        0..1_000 => count.to_string(),
        1_000..10_000 => format!("{:.1}k", count_of(1e3)),
        10_000..1_000_000 => format!("{:.0}k", count_of(1e3)),
        _ => format!("{:.1}M", count_of(1e6)),
    }
}

fn counted(count: usize, what: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {what}{s}")
}

fn sessions(count: usize) -> String {
    counted(count, "session")
}
