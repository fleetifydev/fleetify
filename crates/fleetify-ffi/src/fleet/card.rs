//! What a card of Fleet's map says of its session.

use fleetify_viewmodel::fleet::face::{
    Face, FaceServer, Graphic, Lines, Note, Room, Row, RowTone, Segment, Tick, TickKind, TurnBar,
    TurnEnd,
};

use super::state::FleetStanding;
use crate::settings::providers::ProviderTone;

/// A closed card's face, as much of it as there is room for.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetCard {
    /// The session's.
    pub id: String,
    pub standing: FleetStanding,
    pub title: String,
    /// How long it works, or how long ago it did something.
    pub time: String,
    /// What it does, or did last.
    pub doing: Option<String>,
    /// How many lines that may take.
    pub lines: u32,
    pub rows: Vec<FleetRow>,
    /// Under them two columns: its latest steps, and the files it changed.
    pub steps: Vec<FleetRow>,
    pub files: Vec<FleetRow>,
    pub servers: Vec<FleetServer>,
    /// The quiet line at the foot.
    pub facts: String,
    pub changed: Option<FleetChanged>,
    /// What it says under the pointer, or nothing.
    pub hint: String,
}

/// The lines that were written and removed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetLines {
    /// "+1.2k".
    pub added: String,
    /// "−14".
    pub removed: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetChanged {
    pub lines: FleetLines,
    /// "3 files changed".
    pub about: String,
}

/// A server that the agent works on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetServer {
    pub name: String,
    pub tone: ProviderTone,
    pub about: String,
}

/// A detail row.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetRow {
    /// `None` in a column without labels, and empty under a row that says it.
    pub label: Option<String>,
    pub graphic: Option<FleetGraphic>,
    pub value: String,
    pub note: Option<FleetNote>,
    pub tone: FleetRowTone,
}

/// What a row ends on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetNote {
    Plain { text: String },
    Bad { text: String },
    Lines { lines: FleetLines },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetRowTone {
    Plain,
    Warning,
    Failed,
}

/// What a row draws before its value. Shares are of 1.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FleetGraphic {
    Plan {
        steps: Vec<FleetPlanStep>,
    },
    /// How much of a long plan is done.
    Share {
        done: f64,
    },
    /// How far the turn is, and the mark of the usual one.
    Pace {
        at: f64,
        usual: f64,
        is_over: bool,
    },
    Ticks {
        ticks: Vec<FleetTick>,
    },
    Turns {
        turns: Vec<FleetTurn>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetPlanStep {
    Open,
    Now,
    Done,
}

/// A step the agent made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetTick {
    Edit,
    Run,
    Read,
    Failed,
    /// It is made at the moment.
    LiveEdit,
    LiveRun,
    LiveRead,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetTurn {
    /// Its share of the longest one's.
    pub height: f64,
    pub end: FleetTurnEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetTurnEnd {
    Well,
    Failed,
    Stopped,
}

impl FleetCard {
    pub(super) fn of(id: &str, face: &Face, room: Room, hint: String) -> Self {
        let fitted = face.fitted(room);
        let rows = |rows: Vec<Row>| rows.into_iter().map(Into::into).collect();
        let (steps, files) = fitted.beside.unwrap_or_default();
        Self {
            id: id.to_owned(),
            standing: face.state.into(),
            title: face.title.clone(),
            time: face.time.clone(),
            // Its lines are for the card to break.
            doing: face.doing.as_ref().map(|doing| {
                let words: Vec<_> = doing.split_whitespace().collect();
                words.join(" ")
            }),
            lines: u32::try_from(fitted.lines).unwrap_or(u32::MAX),
            rows: rows(fitted.rows),
            steps: rows(steps),
            files: rows(files),
            servers: face.servers.iter().map(Into::into).collect(),
            facts: fitted.facts,
            changed: face.changed.as_ref().map(|(files, lines)| FleetChanged {
                lines: (*lines).into(),
                about: match files {
                    1 => "1 file changed".to_owned(),
                    files => format!("{files} files changed"),
                },
            }),
            hint,
        }
    }
}

impl From<Lines> for FleetLines {
    fn from(lines: Lines) -> Self {
        use fleetify_viewmodel::fleet::face::short;
        Self {
            added: format!("+{}", short(lines.added)),
            removed: format!("−{}", short(lines.removed)),
        }
    }
}

impl From<&FaceServer> for FleetServer {
    fn from(server: &FaceServer) -> Self {
        Self {
            name: server.name.clone(),
            tone: server.tone.into(),
            about: server.about.clone(),
        }
    }
}

impl From<Row> for FleetRow {
    fn from(row: Row) -> Self {
        Self {
            label: row.label,
            graphic: row.graphic.map(Into::into),
            value: row.value,
            note: match row.note {
                Note::Plain(text) | Note::Bad(text) if text.is_empty() => None,
                Note::Plain(text) => Some(FleetNote::Plain { text }),
                Note::Bad(text) => Some(FleetNote::Bad { text }),
                Note::Lines(lines) => Some(FleetNote::Lines {
                    lines: lines.into(),
                }),
            },
            tone: match row.tone {
                RowTone::Plain => FleetRowTone::Plain,
                RowTone::Warning => FleetRowTone::Warning,
                RowTone::Failed => FleetRowTone::Failed,
            },
        }
    }
}

impl From<Graphic> for FleetGraphic {
    fn from(graphic: Graphic) -> Self {
        match graphic {
            Graphic::Plan(steps) => Self::Plan {
                steps: steps.into_iter().map(Into::into).collect(),
            },
            Graphic::Share(done) => Self::Share {
                done: done.clamp(0.0, 1.0),
            },
            Graphic::Pace { at, usual, is_over } => Self::Pace {
                at: at.clamp(0.0, 1.0),
                usual: usual.clamp(0.0, 1.0),
                is_over,
            },
            Graphic::Ticks(ticks) => Self::Ticks {
                ticks: ticks.into_iter().map(Into::into).collect(),
            },
            Graphic::Turns(turns) => Self::Turns {
                turns: turns.into_iter().map(Into::into).collect(),
            },
        }
    }
}

impl From<Segment> for FleetPlanStep {
    fn from(step: Segment) -> Self {
        match step {
            Segment::Open => Self::Open,
            Segment::Now => Self::Now,
            Segment::Done => Self::Done,
        }
    }
}

impl From<Tick> for FleetTick {
    fn from(tick: Tick) -> Self {
        match (tick.is_live, tick.is_error, tick.kind) {
            (true, _, TickKind::Edit) => Self::LiveEdit,
            (true, _, TickKind::Run) => Self::LiveRun,
            (true, _, TickKind::Read) => Self::LiveRead,
            (false, true, _) => Self::Failed,
            (false, false, TickKind::Edit) => Self::Edit,
            (false, false, TickKind::Run) => Self::Run,
            (false, false, TickKind::Read) => Self::Read,
        }
    }
}

impl From<TurnBar> for FleetTurn {
    fn from(turn: TurnBar) -> Self {
        Self {
            height: turn.height,
            end: match turn.end {
                TurnEnd::Well => FleetTurnEnd::Well,
                TurnEnd::Failed => FleetTurnEnd::Failed,
                TurnEnd::Stopped => FleetTurnEnd::Stopped,
            },
        }
    }
}
