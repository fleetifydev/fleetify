//! What Fleet's map looks like at a moment. What is on the map is measured from
//! the map's own corner, so that it stays as it is while the map is moved; what
//! lies over it is measured from the view's.

use fleetify_viewmodel::fleet::edges::Edge;
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::lines::{Piece, Point};
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::selection::SideSummary;
use fleetify_viewmodel::fleet::stage::{Drawn, Ring, WayUp};
use fleetify_viewmodel::fleet::wires::{Station, Stroke};

use super::below::FleetBelow;
use super::card::FleetCard;
use super::dive::FleetFront;
use super::top::FleetTop;
use super::work::FleetWork;

/// How a session stands, or the one of a project that needs the user most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetStanding {
    /// It waits for the user.
    Needs,
    Failed,
    Working,
    Done,
}

impl From<NodeState> for FleetStanding {
    fn from(state: NodeState) -> Self {
        match state {
            NodeState::Needs => Self::Needs,
            NodeState::Failed => Self::Failed,
            NodeState::Working => Self::Working,
            NodeState::Done => Self::Done,
        }
    }
}

impl From<FleetStanding> for NodeState {
    fn from(standing: FleetStanding) -> Self {
        match standing {
            FleetStanding::Needs => Self::Needs,
            FleetStanding::Failed => Self::Failed,
            FleetStanding::Working => Self::Working,
            FleetStanding::Done => Self::Done,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetPoint {
    pub x: f64,
    pub y: f64,
}

impl From<Point> for FleetPoint {
    fn from((x, y): Point) -> Self {
        Self { x, y }
    }
}

/// Where the map's corner is in the view, and how large the map is drawn.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetCamera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

/// Where something is drawn, from the map's corner, in px of the screen.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetSpot {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// How large what is on it is.
    pub scale: f64,
    pub opacity: f64,
    /// The island's filter leaves it as it is. What it leaves out steps back.
    pub is_kept: bool,
}

impl FleetSpot {
    pub fn new(drawn: Drawn, is_kept: bool) -> Self {
        let Drawn { at, scale, opacity } = drawn;
        Self {
            x: at.x,
            y: at.y,
            w: at.w,
            h: at.h,
            scale,
            opacity,
            is_kept,
        }
    }
}

/// The map but for its lines, which [`FleetWiring`] has.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDrawing {
    pub camera: FleetCamera,
    /// How large the cards' text is on the map.
    pub text: f64,
    pub hub: Option<FleetSpot>,
    pub heads: Vec<FleetHead>,
    pub folds: Vec<FleetFold>,
    /// Where the cards are. The one that is selected comes last: it lies over
    /// the others.
    pub cards: Vec<FleetCardSpot>,
    /// What the cards say, of those that say something new.
    pub faces: Vec<FleetCard>,
    /// The same of what is under the faces of those that are open.
    pub works: Vec<FleetWork>,
    /// The sessions whose cards are open or on their way there or back, also out
    /// of sight. What was opened in another card is forgotten.
    pub unfolded: Vec<String>,
    pub cursor: FleetCursor,
    pub chips: Vec<FleetChip>,
    pub up: Option<FleetWayUp>,
    /// What the station under the pointer says.
    pub station: Option<FleetSide>,
    pub meanwhile: Option<FleetMeanwhile>,
    pub hand: FleetHand,
    /// What is said of the hub while the pointer is on it.
    pub hint: Option<String>,
}

/// The name over a stack of cards.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetHead {
    pub key: String,
    pub spot: FleetSpot,
    pub name: String,
    /// How many sessions the project has, at the first of its stacks.
    pub count: Option<u32>,
    /// One of them waits or failed.
    pub waits: Option<FleetStanding>,
    /// It reads from the right.
    pub is_left: bool,
    /// It is selected, or the pointer is on it.
    pub is_lit: bool,
}

/// The row for a project's finished sessions.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetFold {
    pub key: String,
    pub spot: FleetSpot,
    pub text: String,
    /// They show, so it leads to hiding them.
    pub is_unfolded: bool,
    pub is_hovered: bool,
}

/// A card's place, and how it stands out.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetCardSpot {
    pub id: String,
    pub spot: FleetSpot,
    /// Once it is open, or on its way there or back.
    pub open: Option<FleetOpening>,
    pub is_hovered: bool,
    /// The pointer is on its face, which opens or closes it.
    pub is_face_hovered: bool,
    pub is_selected: bool,
    pub is_picked: bool,
    /// The key that jumps to it, while the keyboard is used.
    pub number: Option<u32>,
    /// The light around it, just after its state changed.
    pub ring: Option<FleetRing>,
}

/// How far a card is open. Its body lies under its face, and as much of it
/// shows as there is room for.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetOpening {
    /// It stays open, or gets there.
    pub is_open: bool,
    /// All of its body shows, so what is in there can be pressed.
    pub is_whole: bool,
    /// How large the text of its face is on the map.
    pub text: f64,
    /// How high its face is, and how much of its body shows, px of the screen.
    pub face: f64,
    pub body: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetRing {
    pub standing: FleetStanding,
    /// How far it goes, px of the map.
    pub width: f64,
    pub strength: f64,
}

impl From<Ring> for FleetRing {
    fn from(ring: Ring) -> Self {
        Self {
            standing: ring.state.into(),
            width: ring.width,
            strength: f64::from(ring.strength),
        }
    }
}

/// The ring around what is selected. It glides from one to the next.
#[derive(Debug, Clone, Copy, Default, PartialEq, uniffi::Record)]
pub struct FleetCursor {
    /// Where it is, or was before it went out.
    pub at: Option<FleetBox>,
    pub is_on: bool,
    /// It has arrived around a card.
    pub has_arrived: bool,
}

/// A place from the map's corner, in px of the screen.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FleetEdge {
    Top,
    Right,
    Bottom,
    Left,
}

impl From<Edge> for FleetEdge {
    fn from(edge: Edge) -> Self {
        match edge {
            Edge::Top => Self::Top,
            Edge::Right => Self::Right,
            Edge::Bottom => Self::Bottom,
            Edge::Left => Self::Left,
        }
    }
}

/// What points at the sessions that wait for the user out of sight.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetChip {
    pub edge: FleetEdge,
    /// The nearest first.
    pub sessions: Vec<String>,
    pub name: String,
    /// "+2", for the others.
    pub more: Option<String>,
    pub is_failed: bool,
    /// Its middle in the view, and how wide it is.
    pub middle: FleetPoint,
    pub width: f64,
}

/// The way up from what is selected.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetWayUp {
    pub name: String,
    /// It leads to the hub, whose mark it shows.
    pub is_hub: bool,
    /// Its corner on the map, unscaled: the right one if it `ends_there`.
    pub at: FleetPoint,
    pub ends_there: bool,
}

impl From<WayUp> for FleetWayUp {
    fn from(up: WayUp) -> Self {
        Self {
            name: up.name,
            is_hub: up.is_hub,
            at: up.at.into(),
            ends_there: up.ends_there,
        }
    }
}

/// What a station says of its side.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetSide {
    /// Where the station is on the map, unscaled.
    pub at: FleetPoint,
    pub is_left: bool,
    pub projects: Vec<FleetProject>,
    pub agents: u32,
    pub needs: u32,
    pub failed: u32,
    pub working: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetProject {
    pub name: String,
    pub standing: FleetStanding,
    pub agents: u32,
}

impl FleetSide {
    pub(super) fn of(summary: SideSummary, at: Point, is_left: bool) -> Self {
        let projects = summary.projects.into_iter();
        let projects = projects.map(|(name, state, agents)| FleetProject {
            name,
            standing: state.into(),
            agents: counted(agents),
        });
        Self {
            at: at.into(),
            is_left,
            projects: projects.collect(),
            agents: counted(summary.agents),
            needs: counted(summary.needs),
            failed: counted(summary.failed),
            working: counted(summary.working),
        }
    }
}

pub(super) fn counted(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// What happened while the window was out of sight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FleetMeanwhile {
    pub needs: u32,
    pub failed: u32,
    pub finished: u32,
}

/// The pointer's shape over the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetHand {
    Open,
    /// The map is dragged.
    Closed,
    /// It is on something to press.
    Points,
}

// ── The lines ──

/// What lies under the cards. Everything is on the map, unscaled.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetWiring {
    /// In the order to draw them.
    pub strokes: Vec<FleetStroke>,
    pub stations: Vec<FleetStation>,
    pub hub: Option<FleetHub>,
    /// It has to be asked for again with the next frame.
    pub is_moving: bool,
    /// An agent works, whose line breathes: about 30 frames a second are
    /// enough for that.
    pub breathes: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetStroke {
    pub from: FleetPoint,
    pub pieces: Vec<FleetPiece>,
    pub width: f64,
    /// How much of the text's colour it has, over the page's.
    pub share: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum FleetPiece {
    Straight {
        to: FleetPoint,
    },
    /// A quadratic curve that heads for `by`.
    Bend {
        by: FleetPoint,
        to: FleetPoint,
    },
}

impl From<Stroke> for FleetStroke {
    fn from(stroke: Stroke) -> Self {
        let pieces = stroke.course.pieces.into_iter().map(|piece| match piece {
            Piece::Straight(to) => FleetPiece::Straight { to: to.into() },
            Piece::Bend { by, to } => FleetPiece::Bend {
                by: by.into(),
                to: to.into(),
            },
        });
        Self {
            from: stroke.course.from.into(),
            pieces: pieces.collect(),
            width: stroke.width,
            share: f64::from(stroke.share),
            opacity: f64::from(stroke.opacity),
        }
    }
}

/// Where the lines of a side part.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetStation {
    pub at: FleetPoint,
    pub scale: f64,
    pub share: f64,
    pub opacity: f64,
}

impl From<Station> for FleetStation {
    fn from(station: Station) -> Self {
        Self {
            at: station.at.into(),
            scale: station.scale,
            share: f64::from(station.share),
            opacity: f64::from(station.opacity),
        }
    }
}

/// The hub's mark and name.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetHub {
    pub middle: FleetPoint,
    pub scale: f64,
    pub opacity: f64,
    /// The lines of its mark, on the mark's grid.
    pub bars: Vec<FleetHubBar>,
    /// How far its name has come.
    pub word: f64,
    /// How strong the light around it is.
    pub glow: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetHubBar {
    pub width: f64,
    pub y: f64,
    pub opacity: f64,
}

// ── What it asks for ──

/// What is left to do after something happened to the map.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetStir {
    /// It looks different now.
    pub redraws: bool,
    /// It has to be given frames from now on, until one says that it rests.
    pub moves: bool,
    /// What stands over it, where that is something new.
    pub top: Option<FleetTop>,
    /// The same of what stands under it.
    pub below: Option<FleetBelow>,
    /// The same of what stands in front of it.
    pub front: Option<FleetFront>,
    /// The session that a key answered. A moment later the map goes on from
    /// there, with `go_on_from`.
    pub answered: Option<String>,
}

/// Something on the map to press.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetNode {
    Hub,
    /// The name over a stack of cards.
    Head {
        key: String,
    },
    /// The row for a project's finished sessions.
    Fold {
        key: String,
    },
    Card {
        session_id: String,
    },
}

impl From<FleetNode> for Node {
    fn from(node: FleetNode) -> Self {
        match node {
            FleetNode::Hub => Self::Hub,
            FleetNode::Head { key } => Self::Head(key),
            FleetNode::Fold { key } => Self::Fold(key),
            FleetNode::Card { session_id } => Self::Card(session_id),
        }
    }
}

/// What a key did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetKey {
    /// It means nothing here.
    Unused,
    Used,
    /// It searches the sessions and commands.
    Finds,
    /// It leads to the chat of a session.
    Opens {
        session_id: String,
    },
    /// The composer that shows gets the keyboard.
    Writes,
    /// It leads to the workspace of the agent that the user is inside of.
    Works,
    /// It leads to the page for a new session.
    Starts,
}
