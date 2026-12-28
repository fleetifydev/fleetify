//! The session list: which sessions it shows, in what order, under which
//! headings, and what each row says.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fleetify_client::protocol::Session;
use indexmap::IndexMap;

use super::order::Place;
use crate::collation::Collation;
use crate::{clock, js};

/// The tool of a session that makes pictures and videos.
const STUDIO_TOOLS: [&str; 1] = ["higgsfield"];

/// Whether sessions of this tool make pictures and videos, rather than being
/// an agent's.
pub fn is_studio_tool(tool: &str) -> bool {
    STUDIO_TOOLS.contains(&tool)
}

/// What the list needs to know of a session's chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatGlance {
    /// A turn runs, whatever the session's own status says.
    pub streaming: bool,
    /// The agent waits for the user to allow a tool.
    pub asks_permission: bool,
    /// What it is at, on one line: what it asks, the tool it runs, or the
    /// last thing it said. Empty when nothing of the chat is known.
    pub detail: String,
    /// The first thing the user asked, on one line.
    pub first_ask: String,
    /// The sub-agents it started, in the order they came.
    pub subagents: Vec<Subagent>,
}

/// A sub-agent of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Subagent {
    pub id: String,
    /// What it was asked.
    pub title: String,
    pub state: SubagentState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SubagentState {
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SortBy {
    /// The order the user gave them.
    #[default]
    Recent,
    Status,
    Name,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum GroupBy {
    #[default]
    Project,
    Status,
    None,
}

/// The two halves of the app, which list different sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Workspace,
    Studio,
}

/// How the user has set the list up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListOptions {
    pub mode: Mode,
    pub search: String,
    pub sort_by: SortBy,
    pub group_by: GroupBy,
    /// The headings folded shut, by name.
    pub folded_groups: HashSet<String>,
    /// The sessions whose nested rows are folded away.
    pub folded_nests: HashSet<String>,
    /// The sessions that are open: one, or one in each pane.
    pub open: Vec<String>,
    /// Sessions that are not listed: those a routine started.
    pub hidden: HashSet<String>,
}

/// One line of the list, top to bottom. What is folded away is there too: the
/// rows of a folded [`Group`](Self::Group) up to the next one, and the nested
/// rows after a [`Session`](Self::Session) whose nest is folded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "SessionListEntry")
)]
pub enum Entry {
    /// The heading over the pinned sessions.
    Pinned {
        count: usize,
    },
    /// The quiet name of a group within the pinned ones.
    PinnedGroup {
        name: String,
    },
    /// The heading of a group.
    Group(Group),
    Session(Row),
    /// A sub-agent of the session above, nested under it.
    Subagent {
        session_id: String,
        agent: Subagent,
    },
}

/// The heading of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SessionGroup")
)]
pub struct Group {
    pub name: String,
    pub count: usize,
    pub folded: bool,
    /// It is folded and one of its sessions waits for the user.
    pub alert: bool,
}

/// A session's row.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SessionRow")
)]
pub struct Row {
    pub id: String,
    pub title: String,
    /// The second line. A nested row doesn't show it.
    pub line: String,
    pub state: RowState,
    pub tool: String,
    pub pinned: bool,
    /// It is open.
    pub open: bool,
    /// How long ago it was last used: "4m".
    pub ago: String,
    /// The digit of the shortcut that opens it, for the first nine.
    pub shortcut: Option<u8>,
    /// It was started from the session above, and shows under it.
    pub nested: bool,
    /// How many rows are nested under it.
    pub nest: usize,
    /// They are folded away.
    pub nest_folded: bool,
}

/// What a session's row says it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "SessionRowState")
)]
pub enum RowState {
    /// It is the user's turn.
    Waiting,
    Running,
    Error,
    Starting,
    Idle,
}

/// Names an entry from one version of the list to the next.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) enum EntryKey {
    Pinned,
    PinnedGroup(String),
    Group(String),
    Session(String),
    Subagent(String, String),
}

impl Entry {
    pub(crate) fn key(&self) -> EntryKey {
        match self {
            Self::Pinned { .. } => EntryKey::Pinned,
            Self::PinnedGroup { name } => EntryKey::PinnedGroup(name.clone()),
            Self::Group(group) => EntryKey::Group(group.name.clone()),
            Self::Session(row) => EntryKey::Session(row.id.clone()),
            Self::Subagent { session_id, agent } => {
                EntryKey::Subagent(session_id.clone(), agent.id.clone())
            }
        }
    }
}

/// The last part of a path, which is what a project is called.
pub fn folder_name(path: &str) -> &str {
    let last = path.rsplit(['/', '\\']).find(|part| !part.is_empty());
    last.unwrap_or(path)
}

/// Where a session is open outside the app, and what it does there: "Open in a
/// terminal · Working" (`externalStatusText`).
pub fn open_elsewhere(session: &Session) -> Option<String> {
    let place = match session.external_where.as_deref()? {
        "terminal" => "Open in a terminal",
        "background" => "Running in the background",
        _ => return None,
    };
    let does = match session.external_state.as_deref() {
        Some("working") => "Working",
        Some("idle") => "Idle",
        Some("needs_you") => "Waiting for you",
        _ => return Some(place.to_owned()),
    };
    Some(format!("{place} · {does}"))
}

/// The last two parts of a path.
pub fn folder_tail(path: &str) -> String {
    let separator = if path.contains('\\') { "\\" } else { "/" };
    let parts: Vec<_> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    parts[parts.len().saturating_sub(2)..].join(separator)
}

impl Row {
    /// What the agent is at, or what it said last, which the row's
    /// [`line`](Self::line) has among other words. `None` when that has only
    /// words that stand in for it.
    pub fn detail(&self) -> Option<&str> {
        let standing_in = [
            "Waiting for you",
            "Working…",
            "Stopped with an error",
            "Starting…",
            "Ready",
        ];
        if self.state == RowState::Idle {
            let (_, said) = self.line.split_once('“')?;
            return Some(said.trim_end_matches('”'));
        }
        (!standing_in.contains(&&*self.line)).then_some(&*self.line)
    }
}

/// The list, as it shows at a moment.
pub struct Listing<'a> {
    /// Unix milliseconds.
    pub now: i64,
    pub chats: &'a HashMap<String, ChatGlance>,
    pub options: &'a ListOptions,
    pub collation: &'a Collation,
}

/// The sessions of the list in its order, before they are grouped.
#[derive(Debug)]
pub struct Sorted<'a>(Vec<&'a Session>);

impl Sorted<'_> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What [`super::order::plan_drop`] goes by.
    pub fn places(&self) -> Vec<Place> {
        let place = |session: &&Session| Place {
            id: session.id.clone(),
            group: folder_name(&session.project_path).to_owned(),
            pinned: session.pinned,
        };
        self.0.iter().map(place).collect()
    }
}

impl Listing<'_> {
    /// Those of `sessions`, in the backend's order, that the list shows.
    pub fn sort<'a>(&self, sessions: &'a [Session]) -> Sorted<'a> {
        let search = self.options.search.to_lowercase();
        let studio = self.options.mode == Mode::Studio;
        let mut listed: Vec<&Session> = sessions
            .iter()
            .filter(|session| !self.options.hidden.contains(&session.id))
            .filter(|session| is_studio_tool(&session.tool) == studio)
            .filter(|session| search.is_empty() || session.title.to_lowercase().contains(&search))
            .collect();
        listed.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| match self.options.sort_by {
                    SortBy::Recent => std::cmp::Ordering::Equal,
                    SortBy::Status => status_rank(&a.status).cmp(&status_rank(&b.status)),
                    SortBy::Name => self.collation.compare(&a.title, &b.title),
                })
        });
        Sorted(listed)
    }

    /// The list's lines.
    pub fn entries(&self, sorted: &Sorted<'_>) -> Vec<Arc<Entry>> {
        let sorted = &sorted.0;
        let listed: HashSet<&str> = sorted.iter().map(|s| s.id.as_str()).collect();
        // The session one is nested under. A pinned one stays among the
        // pinned.
        let parent = |session: &Session| {
            let parent = session.parent_id.as_deref()?;
            let nested = !session.pinned && parent != session.id && listed.contains(parent);
            nested.then(|| parent.to_owned())
        };
        let mut nested: HashMap<String, Vec<&Session>> = HashMap::new();
        for session in sorted {
            if let Some(parent) = parent(session) {
                nested.entry(parent).or_default().push(session);
            }
        }
        let shortcuts: HashMap<&str, u8> = sorted
            .iter()
            .map(|session| session.id.as_str())
            .zip(1..=9)
            .collect();
        let rows = Rows {
            listing: self,
            nested,
            shortcuts,
        };

        let mut entries = Vec::new();
        let pinned: Vec<&Session> = sorted.iter().copied().filter(|s| s.pinned).collect();
        if !pinned.is_empty() {
            entries.push(Entry::Pinned {
                count: pinned.len(),
            });
        }
        let groups = self.grouped(&pinned);
        let named = groups.len() > 1;
        for (name, sessions) in groups {
            if named && !name.is_empty() {
                entries.push(Entry::PinnedGroup { name });
            }
            for session in sessions {
                rows.add(session, &mut entries);
            }
        }

        let rest: Vec<&Session> = sorted
            .iter()
            .copied()
            .filter(|session| !session.pinned && parent(session).is_none())
            .collect();
        for (name, sessions) in self.grouped(&rest) {
            if !name.is_empty() {
                let folded = self.options.folded_groups.contains(&name);
                let waits = |session: &&Session| session.status == "waiting" || needs_you(session);
                entries.push(Entry::Group(Group {
                    count: sessions.len(),
                    folded,
                    alert: folded && sessions.iter().any(waits),
                    name,
                }));
            }
            for session in sessions {
                rows.add(session, &mut entries);
            }
        }
        entries.into_iter().map(Arc::new).collect()
    }

    fn grouped<'a>(&self, sessions: &[&'a Session]) -> Vec<(String, Vec<&'a Session>)> {
        let mut groups: IndexMap<String, Vec<&Session>> = IndexMap::new();
        if self.options.group_by == GroupBy::Status {
            for name in ["Your turn", "Working", "Failed", "Idle"] {
                groups.insert(name.to_owned(), vec![]);
            }
        }
        for session in sessions {
            let name = match self.options.group_by {
                GroupBy::Project => folder_name(&session.project_path),
                GroupBy::Status => self.state_group(session),
                GroupBy::None => "",
            };
            groups.entry(name.to_owned()).or_default().push(session);
        }
        groups.retain(|_, sessions| !sessions.is_empty());
        groups.into_iter().collect()
    }

    fn state_group(&self, session: &Session) -> &'static str {
        match self.status(session) {
            _ if needs_you(session) => "Your turn",
            "waiting" => "Your turn",
            "running" | "starting" => "Working",
            _ if works_elsewhere(session) => "Working",
            "error" => "Failed",
            _ => "Idle",
        }
    }

    /// The session's status, waiting while its chat asks for a permission.
    fn status<'a>(&self, session: &'a Session) -> &'a str {
        let asks = self
            .chats
            .get(&session.id)
            .is_some_and(|chat| chat.asks_permission);
        if asks {
            "waiting"
        } else {
            &session.status
        }
    }
}

struct Rows<'a> {
    listing: &'a Listing<'a>,
    nested: HashMap<String, Vec<&'a Session>>,
    shortcuts: HashMap<&'a str, u8>,
}

impl Rows<'_> {
    /// Adds `session`'s row and those nested under it.
    fn add(&self, session: &Session, entries: &mut Vec<Entry>) {
        let nested = self.nested.get(&session.id).map_or(&[][..], Vec::as_slice);
        let mut row = self.row(session, nested.len());
        row.nest_folded = self.listing.options.folded_nests.contains(&session.id);
        entries.push(Entry::Session(row));
        for session in nested {
            let mut row = self.row(session, 0);
            row.nested = true;
            entries.push(Entry::Session(row));
        }
        let agents = self.listing.chats.get(&session.id);
        for agent in agents.map_or(&[][..], |chat| &chat.subagents) {
            entries.push(Entry::Subagent {
                session_id: session.id.clone(),
                agent: agent.clone(),
            });
        }
    }

    fn row(&self, session: &Session, nested: usize) -> Row {
        let listing = self.listing;
        let quiet = ChatGlance::default();
        let chat = listing.chats.get(&session.id).unwrap_or(&quiet);
        let state = row_state(listing.status(session), session, chat.streaming);
        // A new session is named after its project, which its heading already
        // says: the row shows what was asked instead.
        let title = if session.title != folder_name(&session.project_path) {
            &session.title
        } else if chat.first_ask.is_empty() {
            "New session"
        } else {
            &chat.first_ask
        };
        let used = session.last_accessed.as_ref();
        let used = clock::parse(used.unwrap_or(&session.created_at));
        Row {
            id: session.id.clone(),
            title: title.to_owned(),
            line: line(state, session, &chat.detail),
            state,
            tool: session.tool.clone(),
            pinned: session.pinned,
            open: listing.options.open.contains(&session.id),
            ago: used.map_or_else(String::new, |at| clock::ago(listing.now - at)),
            shortcut: self.shortcuts.get(session.id.as_str()).copied(),
            nested: false,
            nest: nested + chat.subagents.len(),
            nest_folded: false,
        }
    }
}

fn status_rank(status: &str) -> u8 {
    match status {
        "running" => 0,
        "waiting" => 1,
        "error" => 2,
        "starting" => 3,
        "stopped" => 5,
        _ => 4,
    }
}

/// It is open in a terminal, and waits for the user there.
fn needs_you(session: &Session) -> bool {
    session.external_state.as_deref() == Some("needs_you")
}

fn works_elsewhere(session: &Session) -> bool {
    session.external_state.as_deref() == Some("working")
}

fn row_state(status: &str, session: &Session, streaming: bool) -> RowState {
    let status = if streaming { "running" } else { status };
    match status {
        _ if needs_you(session) => RowState::Waiting,
        "waiting" => RowState::Waiting,
        "running" => RowState::Running,
        _ if works_elsewhere(session) => RowState::Running,
        "error" => RowState::Error,
        "starting" => RowState::Starting,
        _ => RowState::Idle,
    }
}

/// The row's second line, in plain words.
fn line(state: RowState, session: &Session, detail: &str) -> String {
    let or = |plain: &str| if detail.is_empty() { plain } else { detail }.to_owned();
    match state {
        RowState::Waiting => or("Waiting for you"),
        RowState::Running => or("Working…"),
        RowState::Error => or("Stopped with an error"),
        RowState::Starting => "Starting…".to_owned(),
        RowState::Idle => {
            let branch = session.worktree_branch.as_deref().filter(|b| !b.is_empty());
            match (branch, detail) {
                (None, "") => "Ready".to_owned(),
                (Some(branch), "") => branch.to_owned(),
                (None, said) => format!("“{said}”"),
                (Some(branch), said) => format!("{branch} · “{said}”"),
            }
        }
    }
}

/// The first line of `text` that says something, without markdown's marks, at
/// most a row long.
pub fn one_line(text: &str) -> String {
    let line = js::trim(text)
        .split('\n')
        .find(|line| !js::trim(line).is_empty())
        .unwrap_or("");
    let line: String = line
        .chars()
        .filter(|c| !matches!(c, '`' | '*' | '#' | '>'))
        .collect();
    let mut plain = String::with_capacity(line.len());
    for word in line.split(js::is_space).filter(|word| !word.is_empty()) {
        // Marks of emphasis go. An underscore inside a word stays.
        let word = word.trim_matches('_');
        if !word.is_empty() {
            if !plain.is_empty() {
                plain.push(' ');
            }
            plain.push_str(word);
        }
    }
    if js::len(&plain) > 90 {
        format!("{}…", js::head(&plain, 89))
    } else {
        plain
    }
}
