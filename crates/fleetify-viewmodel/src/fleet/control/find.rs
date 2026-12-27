//! The control centre's search, and the commands it finds
//! (`fleet-commands.ts`, and their list in `fleet-roots.tsx`).

use crate::fleet::layout::NodeState;
use crate::fleet::map::CameraMode;
use crate::js;

/// How well `text` answers `query`; 0 if it doesn't. The start of the text
/// beats the start of a word, that beats any other part, and that letters
/// which only come in order, so that "nw" finds "Next waiting".
pub fn score(query: &str, text: &str) -> f64 {
    let query = js::trim(query).to_lowercase();
    if query.is_empty() {
        return 1.0;
    }
    let text = text.to_lowercase();
    let length = js::len(&text);
    if text.starts_with(&query) {
        return 100.0 - (length - js::len(&query)).min(40) as f64 / 4.0;
    }
    let is_letter = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let words: Vec<_> = text.split(|c| !is_letter(c)).collect();
    let starts_a_word = |part: &str| words.iter().any(|word| word.starts_with(part));
    if starts_a_word(&query) {
        return 80.0;
    }
    if query.split_whitespace().all(starts_a_word) {
        return 70.0;
    }
    if text.contains(&query) {
        return 60.0;
    }
    let mut left = query.chars().peekable();
    for letter in text.chars() {
        left.next_if_eq(&letter);
    }
    if left.peek().is_none() {
        30.0 - (length as f64 / 10.0).min(20.0)
    } else {
        0.0
    }
}

/// Those of `all` that answer, best first. `rank` puts equal ones in order.
fn best<T, R: Ord>(all: Vec<T>, score: impl Fn(&T) -> f64, rank: impl Fn(&T) -> R) -> Vec<T> {
    let scored = all.into_iter().map(|one| (score(&one), one));
    let mut found: Vec<_> = scored.filter(|(score, _)| *score >= 1.0).collect();
    found.sort_by(|(a, one), (b, other)| b.total_cmp(a).then_with(|| rank(one).cmp(&rank(other))));
    found.into_iter().map(|(_, one)| one).collect()
}

/// A session, as it can be found.
#[derive(Debug, Clone, Copy)]
pub struct Findable<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub project: &'a str,
    pub branch: &'a str,
    pub model: &'a str,
    pub state: NodeState,
}

/// The sessions that answer `query`, best first.
pub fn sessions<'a>(query: &str, all: Vec<Findable<'a>>) -> Vec<Findable<'a>> {
    let answers = |session: &Findable| {
        score(query, session.title)
            .max(score(query, session.project) * 0.85)
            .max(score(query, session.branch) * 0.8)
            .max(score(query, session.model) * 0.7)
    };
    best(all, answers, |session| super::urgency(session.state))
}

/// Something that the map can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub label: String,
    /// More words that it answers to.
    keywords: &'static str,
    /// The key that does the same on the map.
    pub key: Option<&'static str>,
    /// It asks once more before it is done.
    pub is_danger: bool,
    pub order: Order,
}

/// What a command does. One for a session is for the selected one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Allow {
        always: bool,
    },
    Deny,
    Dive,
    OpenPage,
    Talk,
    ToggleCard,
    Session(SessionOrder),
    CopyBranch,
    Next,
    Previous,
    Back,
    NextFailed,
    AtWork,
    Hub,
    ToggleCards,
    /// Shows only the sessions in this state, or all.
    Only(Option<NodeState>),
    ToggleFeed,
    Fit,
    ToggleZoom,
    FullSize,
    ZoomIn,
    ZoomOut,
    Keys,
    Camera(CameraMode),
    Recenter,
    New,
    MessageAll,
    StopAll,
}

/// What can be done with any session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOrder {
    Stop,
    Restart,
    Fork,
    Pin(bool),
}

impl SessionOrder {
    pub fn of(is_working: bool, is_pinned: bool) -> impl Iterator<Item = Self> {
        let stop = is_working.then_some(Self::Stop);
        let others = [Self::Restart, Self::Fork, Self::Pin(!is_pinned)];
        stop.into_iter().chain(others)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stop => "Stop",
            Self::Restart => "Restart",
            Self::Fork => "Fork",
            Self::Pin(true) => "Pin",
            Self::Pin(false) => "Unpin",
        }
    }
}

/// What the commands depend on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    pub selected: Option<Selected>,
    pub has_open_card: bool,
    pub filter: Option<NodeState>,
    pub is_feed_open: bool,
    pub camera: CameraMode,
    /// How many agents are at work.
    pub working: usize,
}

/// The session that is selected on the map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selected {
    pub title: String,
    /// The tool that it asks to use.
    pub asks_for: Option<String>,
    pub is_open: bool,
    pub is_working: bool,
    pub is_pinned: bool,
    pub has_branch: bool,
}

/// How the camera's modes are called, and what each does.
pub const CAMERAS: [(CameraMode, &str, &str); 3] = [
    (
        CameraMode::Follow,
        "Follow",
        "auto follow fleet still The camera goes to whatever needs you, and back to the work once \
         you have answered.",
    ),
    (
        CameraMode::Fleet,
        "Fleet",
        "auto follow fleet still The whole fleet stays in frame. The camera reframes as agents \
         come and go, but never flies to one card.",
    ),
    (
        CameraMode::Still,
        "Still",
        "auto follow fleet still The camera stays where you put it. Nothing moves it but you.",
    ),
];

/// What is said once the camera has another mode.
pub fn camera_says(mode: CameraMode) -> String {
    let name = CAMERAS.iter().find(|(of, ..)| *of == mode);
    let name = name.map_or("", |(_, name, _)| name);
    format!("Camera: {name}")
}

/// Everything that the map can do now.
pub fn commands(standing: &Standing) -> Vec<Command> {
    let command = |label: String, keywords, key, order| Command {
        label,
        keywords,
        key,
        is_danger: false,
        order,
    };
    let mut all = Vec::new();
    if let Some(selected) = &standing.selected {
        let title = match selected.title.as_str() {
            "" => "this session",
            title => title,
        };
        if let Some(tool) = &selected.asks_for {
            let allow = |always| Order::Allow { always };
            all.extend([
                command(
                    format!("Allow {tool} for {title}"),
                    "yes approve permission",
                    Some("A"),
                    allow(false),
                ),
                command(
                    format!("Deny {tool} for {title}"),
                    "no reject permission",
                    Some("D"),
                    Order::Deny,
                ),
                command(
                    format!("Always allow {tool}"),
                    "approve permission",
                    None,
                    allow(true),
                ),
            ]);
        }
        let turn = if selected.is_open { "Close" } else { "Open" };
        all.extend([
            command(
                format!("Dive into {title}"),
                "open enter full chat cockpit",
                Some("↵"),
                Order::Dive,
            ),
            command(
                format!("Go to {title}'s own page"),
                "leave navigate",
                Some("⇧O"),
                Order::OpenPage,
            ),
            command(
                format!("Talk to {title}"),
                "reply message send tell",
                Some("R"),
                Order::Talk,
            ),
            command(
                format!("{turn} the card of {title}"),
                "expand collapse details",
                Some("Space"),
                Order::ToggleCard,
            ),
        ]);
        let orders = SessionOrder::of(selected.is_working, selected.is_pinned);
        all.extend(orders.map(|order| {
            let label = format!("{} {title}", order.name());
            command(label, "", None, Order::Session(order))
        }));
        if selected.has_branch {
            let label = "Copy its branch name".to_owned();
            all.push(command(label, "git", None, Order::CopyBranch));
        }
    }
    let mut add = |label: &str, keywords, key, order| {
        all.push(command(label.to_owned(), keywords, key, order));
    };
    add(
        "Next one that needs you",
        "waiting question permission",
        Some("Tab"),
        Order::Next,
    );
    add(
        "Previous one that needs you",
        "waiting back",
        Some("⇧Tab"),
        Order::Previous,
    );
    add(
        "Back to the last selected",
        "previous history",
        Some("⌫"),
        Order::Back,
    );
    add("Next failed agent", "error broken", None, Order::NextFailed);
    add(
        "Every agent at work",
        "working running live",
        None,
        Order::AtWork,
    );
    add("Back to Fleetify", "home center hub", Some("H"), Order::Hub);
    let cards = if standing.has_open_card {
        "Close every card"
    } else {
        "Open the cards that need you"
    };
    add(cards, "collapse expand fold", Some("C"), Order::ToggleCards);
    let states = [
        NodeState::Needs,
        NodeState::Working,
        NodeState::Failed,
        NodeState::Done,
    ];
    for state in states {
        let label = format!("Show only: {}", super::state_name(state));
        add(&label, "filter", None, Order::Only(Some(state)));
    }
    if standing.filter.is_some() {
        add(
            "Show everything",
            "filter clear all",
            None,
            Order::Only(None),
        );
    }
    let feed = if standing.is_feed_open {
        "Hide the activity feed"
    } else {
        "Show the activity feed"
    };
    add(
        feed,
        "log history events timeline",
        Some("L"),
        Order::ToggleFeed,
    );
    add("Fit everything", "zoom out overview", Some("0"), Order::Fit);
    add(
        "Zoom to the selection, or back out",
        "close up overview",
        Some("Z"),
        Order::ToggleZoom,
    );
    add("Full size", "zoom 100 actual", None, Order::FullSize);
    add("Zoom in", "", Some("+"), Order::ZoomIn);
    add("Zoom out", "", Some("−"), Order::ZoomOut);
    add("Keyboard shortcuts", "help keys", Some("?"), Order::Keys);
    for (mode, name, keywords) in CAMERAS {
        let now = if mode == standing.camera {
            " (now)"
        } else {
            ""
        };
        let label = format!("Camera: {name}{now}");
        add(&label, keywords, None, Order::Camera(mode));
    }
    add("Re-center the camera", "auto", None, Order::Recenter);
    add(
        "Start a new session",
        "new agent create spawn open",
        None,
        Order::New,
    );
    if standing.working > 0 {
        let count = standing.working;
        let label = format!("Message every working agent ({count})");
        add(&label, "broadcast tell all", None, Order::MessageAll);
        all.push(Command {
            is_danger: true,
            ..command(
                format!("Stop every agent at work ({count})"),
                "abort kill halt",
                None,
                Order::StopAll,
            )
        });
    }
    all
}

/// The commands that answer `query`, best first.
pub fn matching(query: &str, all: Vec<Command>) -> Vec<Command> {
    let answers =
        |command: &Command| score(query, &command.label).max(score(query, command.keywords) * 0.9);
    best(all, answers, |_| ())
}
