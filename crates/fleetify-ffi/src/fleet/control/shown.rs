//! What the control centre shows, as Swift takes it.

use fleetify_viewmodel::agents::models::effort_label;
use fleetify_viewmodel::fleet::control::desk::{Desk, Foot, Held, NOT_SAVED};
use fleetify_viewmodel::fleet::control::{
    Act, ActLook, Bar, Block, Chip, Choice, Controls, Deed, Errand, Fact, Group, Label, Mini, Part,
    PartKind, Row, Section, Server, Setting, Share, Sign, Stat, Subject, Text, Tone, Took, EFFORTS,
};

use crate::fleet::state::{counted, FleetStanding};
use crate::fleet::top::FleetKeyRow;

/// The control centre but for its foot.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDesk {
    pub tabs: Vec<FleetDeskTab>,
    /// The section that shows, or that a search stands in place of.
    pub section: Section,
    /// What is said of the search beside the sections, while there is one.
    pub results: Option<String>,
    /// What stands in place of the rows when there are none.
    pub nothing: String,
    pub groups: Vec<FleetDeskGroup>,
    /// The row that is picked.
    pub picked: Option<String>,
    /// Its details, and what can be done with it.
    pub blocks: Vec<FleetDeskBlock>,
    pub acts: Vec<FleetDeskAct>,
    /// The actions have the keys, and which of them.
    pub act: Option<u32>,
    pub is_at_acts: bool,
    /// What the keys do now.
    pub hints: Vec<FleetKeyRow>,
}

impl FleetDesk {
    /// `is_unsaved` when `FLEET.md` couldn't be saved.
    pub(super) fn of(desk: &Desk, is_unsaved: bool) -> Self {
        let shown = desk.shown();
        let badges = shown.badges;
        let tabs = Section::ALL.map(|section| {
            let (count, tone) = match section {
                Section::Overview => (badges.urgent, Tone::Warning),
                Section::Agents => (badges.agents, Tone::Plain),
                Section::Projects => (badges.projects, Tone::Plain),
                Section::System => (badges.troubles, Tone::Bad),
                Section::Performance | Section::Providers | Section::Settings => (0, Tone::Plain),
            };
            // How many agents and projects there are is said of none too.
            let is_said = count > 0 || matches!(section, Section::Agents | Section::Projects);
            FleetDeskTab {
                section,
                name: section.name().to_owned(),
                badge: is_said.then(|| count.to_string()),
                tone,
                is_on: desk.is_on(section),
            }
        });
        let hints = desk.hints().into_iter();
        Self {
            tabs: tabs.into(),
            section: desk.section(),
            results: desk.results(),
            nothing: desk.nothing(),
            groups: shown.groups.iter().map(Into::into).collect(),
            picked: desk.row().map(|row| key_of(&row.about)),
            blocks: shown.blocks.iter().map(Into::into).collect(),
            acts: desk
                .acts()
                .iter()
                .map(|act| FleetDeskAct::of(act, desk.asks(act), is_unsaved))
                .collect(),
            act: desk.act_at().map(counted),
            is_at_acts: desk.is_at_acts(),
            hints: hints
                .map(|(keys, does)| FleetKeyRow {
                    keys: keys.to_owned(),
                    does: does.to_owned(),
                })
                .collect(),
        }
    }
}

/// What tells a row from the others of the list.
pub(super) fn key_of(about: &Subject) -> String {
    format!("{about:?}")
}

/// A section, as its tab shows it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskTab {
    pub section: Section,
    pub name: String,
    pub badge: Option<String>,
    /// That of the badge.
    pub tone: Tone,
    pub is_on: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskGroup {
    pub title: String,
    pub rows: Vec<FleetDeskRow>,
}

impl From<&Group> for FleetDeskGroup {
    fn from(group: &Group) -> Self {
        Self {
            title: group.title.clone(),
            rows: group.rows.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskRow {
    pub id: String,
    pub sign: FleetDeskSign,
    pub title: String,
    pub sub: String,
    pub meta: String,
    pub tone: Tone,
    pub is_danger: bool,
}

impl From<&Row> for FleetDeskRow {
    fn from(row: &Row) -> Self {
        Self {
            id: key_of(&row.about),
            sign: (&row.sign).into(),
            title: row.title.clone(),
            sub: row.sub.clone(),
            meta: row.meta.clone(),
            tone: row.tone,
            is_danger: row.is_danger,
        }
    }
}

/// The icon of a row or of its details.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetDeskSign {
    State {
        standing: FleetStanding,
    },
    /// The logo of an agent or a provider.
    Tool {
        id: String,
    },
    /// Fleetify's mark.
    Fleet,
    New,
    Message,
    Stop,
    Archive,
    Fit,
    Mode,
    Camera,
    Rules,
    Effort,
    DefaultModel,
    /// Any setting, at the head of its details.
    Settings,
    Project,
    Model,
    Server,
    Key,
    Command,
}

impl From<&Sign> for FleetDeskSign {
    fn from(sign: &Sign) -> Self {
        match sign {
            Sign::State(state) => Self::State {
                standing: (*state).into(),
            },
            Sign::Tool(id) => Self::Tool { id: id.clone() },
            Sign::Fleet => Self::Fleet,
            Sign::Errand(Errand::New) => Self::New,
            Sign::Errand(Errand::Message) => Self::Message,
            Sign::Errand(Errand::Stop) => Self::Stop,
            Sign::Errand(Errand::Archive) => Self::Archive,
            Sign::Errand(Errand::Fit) => Self::Fit,
            Sign::Setting(Setting::Mode) => Self::Mode,
            Sign::Setting(Setting::Camera) => Self::Camera,
            Sign::Setting(Setting::Rules) => Self::Rules,
            Sign::Setting(Setting::Effort) => Self::Effort,
            Sign::Setting(Setting::Model) => Self::DefaultModel,
            Sign::Settings => Self::Settings,
            Sign::Project => Self::Project,
            Sign::Model => Self::Model,
            Sign::Server => Self::Server,
            Sign::Key => Self::Key,
            Sign::Command => Self::Command,
        }
    }
}

/// A button under the details.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskAct {
    pub label: String,
    /// The key that does the same.
    pub key: Option<String>,
    pub look: ActLook,
    /// It was pressed, and wants a second press.
    pub is_asked: bool,
    /// What went wrong the last time.
    pub trouble: Option<String>,
}

impl FleetDeskAct {
    fn of(act: &Act, is_asked: bool, is_unsaved: bool) -> Self {
        let has_failed = is_unsaved && act.does == Deed::SaveRules;
        Self {
            label: act.label.clone(),
            key: act.key.map(str::to_owned),
            look: act.look,
            is_asked,
            trouble: has_failed.then(|| NOT_SAVED.to_owned()),
        }
    }
}

/// A part of a row's details.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FleetDeskBlock {
    Head {
        sign: FleetDeskSign,
        title: String,
        chip: Option<FleetDeskChip>,
        /// The key that does it on the map.
        key: Option<String>,
    },
    Facts {
        facts: Vec<FleetDeskFact>,
    },
    Words {
        text: String,
        look: Text,
    },
    Code {
        text: String,
        is_bad: bool,
    },
    Stats {
        stats: Vec<FleetDeskStat>,
    },
    /// How many agents are in each state.
    States {
        states: Vec<FleetDeskCount>,
    },
    Bar {
        bar: FleetDeskBar,
    },
    /// How much of a plan is done, from 0 to 1.
    Progress {
        done: f64,
    },
    /// Where the time went.
    Split {
        shares: Vec<FleetDeskShare>,
    },
    /// Where a turn has got, with marks at its usual time and at a long one.
    /// From 0 to 1.
    Pace {
        at: f64,
        usual: Option<f64>,
        long: Option<f64>,
        is_slow: bool,
    },
    /// What was used of a model.
    Model {
        name: String,
        figures: Vec<String>,
    },
    Servers {
        servers: Vec<FleetDeskServer>,
    },
    Agents {
        agents: Vec<FleetDeskAgent>,
    },
    Choices {
        choices: Vec<FleetDeskChoice>,
    },
    /// Where `FLEET.md` is edited.
    Rules,
    /// How a session's agent works, to change it.
    Controls {
        controls: FleetDeskControls,
    },
    Part {
        part: FleetDeskPart,
    },
}

impl From<&Block> for FleetDeskBlock {
    fn from(block: &Block) -> Self {
        match block {
            Block::Head {
                sign,
                title,
                chip,
                key,
            } => Self::Head {
                sign: sign.into(),
                title: title.clone(),
                chip: chip.as_ref().map(Into::into),
                key: key.clone(),
            },
            Block::Facts(facts) => Self::Facts {
                facts: facts.iter().map(Into::into).collect(),
            },
            Block::Text { text, look } => Self::Words {
                text: text.clone(),
                look: *look,
            },
            Block::Code { text, is_bad } => Self::Code {
                text: text.clone(),
                is_bad: *is_bad,
            },
            Block::Stats(stats) => Self::Stats {
                stats: stats.iter().map(Into::into).collect(),
            },
            Block::States(states) => Self::States {
                states: states
                    .iter()
                    .map(|(state, count)| FleetDeskCount {
                        standing: (*state).into(),
                        count: counted(*count),
                    })
                    .collect(),
            },
            Block::Bar(bar) => Self::Bar { bar: bar.into() },
            Block::Progress(done) => Self::Progress { done: *done },
            Block::Split(shares) => Self::Split {
                shares: shares.iter().map(Into::into).collect(),
            },
            Block::Pace {
                at,
                usual,
                long,
                is_slow,
            } => Self::Pace {
                at: *at,
                usual: *usual,
                long: *long,
                is_slow: *is_slow,
            },
            Block::Model { name, figures } => Self::Model {
                name: name.clone(),
                figures: figures.clone(),
            },
            Block::Servers(servers) => Self::Servers {
                servers: servers.iter().map(Into::into).collect(),
            },
            Block::Agents(agents) => Self::Agents {
                agents: agents.iter().map(Into::into).collect(),
            },
            Block::Choices(choices) => Self::Choices {
                choices: choices.iter().map(Into::into).collect(),
            },
            Block::Rules => Self::Rules,
            Block::Controls(controls) => Self::Controls {
                controls: (&**controls).into(),
            },
            Block::Part(part) => Self::Part { part: part.into() },
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskChip {
    pub text: String,
    pub tone: Tone,
}

impl From<&Chip> for FleetDeskChip {
    fn from(chip: &Chip) -> Self {
        Self {
            text: chip.text.clone(),
            tone: chip.tone,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskFact {
    pub text: String,
    pub is_bad: bool,
}

impl From<&Fact> for FleetDeskFact {
    fn from(fact: &Fact) -> Self {
        Self {
            text: fact.text.clone(),
            is_bad: fact.is_bad,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskStat {
    pub label: String,
    pub value: String,
    pub note: String,
    pub tone: Tone,
    /// What it says under the pointer.
    pub hint: Option<String>,
}

impl From<&Stat> for FleetDeskStat {
    fn from(stat: &Stat) -> Self {
        Self {
            label: stat.label.clone(),
            value: stat.value.clone(),
            note: stat.note.clone(),
            tone: stat.tone,
            hint: stat.title.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskCount {
    pub standing: FleetStanding,
    pub count: u32,
}

/// How much of something is used.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskBar {
    pub name: String,
    /// It is the name of the part too.
    pub is_named: bool,
    /// From 0 to 1.
    pub share: f64,
    pub value: String,
    pub note: String,
    pub tone: Tone,
    pub hint: Option<String>,
}

impl From<&Bar> for FleetDeskBar {
    fn from(bar: &Bar) -> Self {
        Self {
            name: bar.name.clone(),
            is_named: bar.is_named,
            share: f64::from(bar.share.min(100)) / 100.0,
            value: bar.value.clone(),
            note: bar.note.clone(),
            tone: bar.tone,
            hint: bar.title.clone(),
        }
    }
}

/// A part of the time that something took.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskShare {
    pub by: Took,
    pub name: String,
    /// From 0 to 1.
    pub share: f64,
    pub time: String,
}

impl From<&Share> for FleetDeskShare {
    fn from(share: &Share) -> Self {
        Self {
            by: share.by,
            name: share.name.to_owned(),
            share: share.share,
            time: share.time.clone(),
        }
    }
}

/// An MCP server that a session runs with.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskServer {
    pub name: String,
    pub status: String,
    /// `None` while it isn't known.
    pub is_up: Option<bool>,
}

impl From<&Server> for FleetDeskServer {
    fn from(server: &Server) -> Self {
        Self {
            name: server.name.clone(),
            status: server.status.clone(),
            is_up: server.is_up,
        }
    }
}

/// An agent in the details of something else.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskAgent {
    pub id: String,
    pub standing: FleetStanding,
    pub title: String,
    pub sub: String,
    pub time: String,
}

impl From<&Mini> for FleetDeskAgent {
    fn from(agent: &Mini) -> Self {
        Self {
            id: agent.id.clone(),
            standing: agent.state.into(),
            title: agent.title.clone(),
            sub: agent.sub.clone(),
            time: agent.time.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskChoice {
    pub label: String,
    /// What it means, in a few words.
    pub hint: Option<String>,
    pub is_on: bool,
}

impl From<&Choice> for FleetDeskChoice {
    fn from(choice: &Choice) -> Self {
        Self {
            label: choice.label.to_owned(),
            hint: choice.hint.map(str::to_owned),
            is_on: choice.is_on,
        }
    }
}

/// Blocks under a name.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskPart {
    pub kind: PartKind,
    pub label: Option<FleetDeskLabel>,
    pub blocks: Vec<FleetDeskBlock>,
}

impl From<&Part> for FleetDeskPart {
    fn from(part: &Part) -> Self {
        Self {
            kind: part.kind,
            label: part.label.as_ref().map(Into::into),
            blocks: part.blocks.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskLabel {
    pub text: String,
    pub tone: Tone,
    pub notes: Vec<FleetDeskFact>,
}

impl From<&Label> for FleetDeskLabel {
    fn from(label: &Label) -> Self {
        Self {
            text: label.text.clone(),
            tone: label.tone,
            notes: label.notes.iter().map(Into::into).collect(),
        }
    }
}

/// How a session's agent works, and what that can be changed to.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskControls {
    pub id: String,
    /// What it may do without asking. Empty for an agent that has no modes.
    pub modes: Vec<FleetDeskOption>,
    pub mode: Option<String>,
    pub efforts: Vec<FleetDeskOption>,
    pub effort: String,
    /// "$0.12 of".
    pub used: String,
    /// In dollars.
    pub limit: Option<f64>,
}

impl From<&Controls> for FleetDeskControls {
    fn from(controls: &Controls) -> Self {
        // One that isn't on offer here shows as the first.
        let effort = EFFORTS.iter().find(|level| **level == controls.effort);
        Self {
            id: controls.id.clone(),
            modes: controls
                .modes
                .iter()
                .map(|mode| FleetDeskOption {
                    id: mode.id.clone(),
                    label: mode.label.clone(),
                })
                .collect(),
            mode: controls.mode.as_ref().map(|mode| mode.id.clone()),
            efforts: EFFORTS
                .iter()
                .map(|level| FleetDeskOption {
                    id: (*level).to_owned(),
                    label: effort_label(level).to_owned(),
                })
                .collect(),
            effort: (*effort.unwrap_or(&EFFORTS[0])).to_owned(),
            used: format!("${:.2} of", controls.used),
            limit: controls.limit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskOption {
    pub id: String,
    pub label: String,
}

// ── Its foot ──

/// What the control centre's foot shows of the map.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetFoot {
    pub held: FleetHeld,
    /// What the camera's button says, and more under the pointer.
    pub camera: String,
    pub camera_hint: String,
    /// "113%".
    pub zoom: String,
    pub has_open_card: bool,
    pub cards_hint: String,
}

impl From<Foot> for FleetFoot {
    fn from(foot: Foot) -> Self {
        Self {
            held: foot.held.into(),
            camera: foot.held.name().to_owned(),
            camera_hint: foot.held.hint().to_owned(),
            zoom: format!("{}%", foot.zoom),
            has_open_card: foot.has_open_card,
            cards_hint: foot.cards_hint().to_owned(),
        }
    }
}

/// Who has the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetHeld {
    /// It stays where it is.
    Still,
    /// The user holds it, so it doesn't follow the work.
    Steered,
    Following,
}

impl From<Held> for FleetHeld {
    fn from(held: Held) -> Self {
        match held {
            Held::Still => Self::Still,
            Held::Steered => Self::Steered,
            Held::Following => Self::Following,
        }
    }
}

/// The buttons in its foot that are about the map alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetFootButton {
    Camera,
    ZoomOut,
    FullSize,
    ZoomIn,
    Fit,
    Cards,
}
