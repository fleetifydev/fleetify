//! What stands in front of Fleet's map: the page of an agent or Fleet's own
//! conversation, which the user dives into and comes out of again, or Fleet's
//! chat in the map's place (`useDive` in `fleet/cockpit.tsx`).
//!
//! The camera goes into the card until that fills the view, and its page comes
//! forward. On the way out it is the other way round.

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;

use super::lines::Point;
use super::map::Node;
use super::stage::Stage;

/// How the camera speeds up on its way in, and slows down on its way out.
const DIVES: CubicBezier = bezier(0.55, 0.0, 0.85, 0.25);
const SURFACES: CubicBezier = bezier(0.15, 0.75, 0.25, 1.0);
const ARRIVES: CubicBezier = bezier(0.2, 0.8, 0.2, 1.0);
const LEAVES: CubicBezier = bezier(0.4, 0.0, 1.0, 1.0);

/// Milliseconds: the camera's way in, when the page starts to come and how long
/// it takes.
const IN: f64 = 480.0;
const PAGE_AFTER: f64 = 260.0;
const PAGE_IN: f64 = 340.0;
/// The page's way out, and the camera's with when it starts.
const PAGE_OUT: f64 = 240.0;
const OUT_AFTER: f64 = 40.0;
const OUT: f64 = 520.0;
/// How large the page is as it starts to come, and once it is gone.
const COMES_FROM: f64 = 0.94;
const GOES_TO: f64 = 0.92;
/// How long another agent's page takes to come where one is already.
const CHANGES: f64 = 220.0;
const CHANGES_FROM: f64 = 0.25;
/// Fleet's composer goes for an agent's own, and comes back a little after.
const COMPOSER_OUT: f64 = 180.0;
const COMPOSER_AFTER: f64 = 150.0;
const COMPOSER_IN: f64 = 250.0;
/// How much larger the map gets, and how high a card counts at most.
const ZOOM: (f64, f64) = (1.4, 2.4);
const HEAD: f64 = 180.0;

const fn bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> CubicBezier {
    CubicBezier { x1, y1, x2, y2 }
}

/// How far along something is that started at `from` and takes `long`.
fn part(now: f64, from: f64, long: f64, along: CubicBezier) -> f64 {
    let time = ((now - from) / long).clamp(0.0, 1.0);
    f64::from(along.at(time as f32))
}

fn between(from: f64, to: f64, part: f64) -> f64 {
    from + (to - from) * part
}

/// Whose page is in front of the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inside {
    Fleet,
    Agent(String),
}

impl Inside {
    fn node(&self) -> Node {
        match self {
            Self::Fleet => Node::Hub,
            Self::Agent(id) => Node::Card(id.clone()),
        }
    }

    pub fn agent(&self) -> Option<&str> {
        match self {
            Self::Fleet => None,
            Self::Agent(id) => Some(id),
        }
    }
}

/// Where the camera goes to: this point of the view stays where it is while the
/// map gets this much larger around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    pub at: Point,
    pub scale: f64,
}

/// How things look at one moment of a dive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// How much larger the map is, around [`Front::zooms_at`].
    pub scale: f64,
    /// How much of each shows.
    pub map: f32,
    pub page: f32,
    /// How large the page is.
    pub size: f64,
    /// What is on the page, besides how much of the page shows.
    pub content: f32,
    /// The composer that is under the map.
    pub composer: f32,
}

impl Look {
    const NONE: Self = Self {
        scale: 1.0,
        map: 1.0,
        page: 0.0,
        size: 1.0,
        content: 1.0,
        composer: 1.0,
    };
}

#[derive(Debug)]
struct Dive {
    inside: Inside,
    zoom: Option<Zoom>,
    since: f64,
    /// When the agent in it became another one.
    changed: Option<f64>,
    /// It is on its way out.
    leaves: bool,
    /// The way in is over: the page can be built.
    landed: bool,
    /// Nothing moves on the way in.
    is_still: bool,
}

impl Dive {
    /// How long the whole way takes.
    fn takes(&self) -> f64 {
        match (self.leaves, self.zoom.is_some()) {
            (false, true) => PAGE_AFTER + PAGE_IN,
            (false, false) => PAGE_IN,
            (true, true) => OUT_AFTER + OUT,
            (true, false) => PAGE_OUT,
        }
    }

    fn look(&self, now: f64) -> Look {
        let passed = now - self.since;
        let most = self.zoom.map_or(1.0, |zoom| zoom.scale);
        let content = self.changed.map_or(1.0, |at| {
            between(CHANGES_FROM, 1.0, part(now, at, CHANGES, easing::EASE_OUT))
        });
        let is_agent = matches!(self.inside, Inside::Agent(_));
        if self.is_still {
            return Look {
                map: 0.0,
                page: 1.0,
                composer: if is_agent { 0.0 } else { 1.0 },
                ..Look::NONE
            };
        }
        let look = if self.leaves {
            let way = part(passed, OUT_AFTER, OUT, SURFACES);
            // Most of the way it is all there already.
            const MOST: f64 = 0.45;
            let near = 1.0 + (most - 1.0) * 0.35;
            let (scale, map) = if self.zoom.is_none() {
                (1.0, 1.0)
            } else if way < MOST {
                (between(most, near, way / MOST), way / MOST)
            } else {
                (between(near, 1.0, (way - MOST) / (1.0 - MOST)), 1.0)
            };
            let gone = part(passed, 0.0, PAGE_OUT, LEAVES);
            Look {
                scale,
                map: map as f32,
                page: 1.0 - gone as f32,
                size: between(1.0, GOES_TO, gone),
                content: content as f32,
                composer: part(passed, COMPOSER_AFTER, COMPOSER_IN, easing::EASE) as f32,
            }
        } else {
            let way = part(passed, 0.0, IN, DIVES);
            let near = 1.0 + (most - 1.0) * 0.45;
            let (scale, map) = if self.zoom.is_none() {
                (1.0, 1.0)
            } else if way < 0.5 {
                (between(1.0, near, way * 2.0), 1.0)
            } else {
                let rest = way * 2.0 - 1.0;
                (between(near, most, rest), 1.0 - rest)
            };
            let after = if self.zoom.is_some() { PAGE_AFTER } else { 0.0 };
            let there = part(passed, after, PAGE_IN, ARRIVES);
            Look {
                scale,
                map: map as f32,
                page: there as f32,
                size: between(COMES_FROM, 1.0, there),
                content: content as f32,
                composer: 1.0 - part(passed, 0.0, COMPOSER_OUT, easing::EASE) as f32,
            }
        };
        let composer = if is_agent { look.composer } else { 1.0 };
        Look { composer, ..look }
    }
}

/// What a key does that was pressed inside of an agent or of Fleet, as far as
/// that is left to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    /// It means nothing there.
    Nothing,
    Done,
    /// The search opens, over the map.
    Finds,
    /// It answers the permission that this session waits for.
    Answers {
        id: String,
        allows: bool,
    },
    /// The agent's workspace opens.
    Workspace,
    /// The composer that shows gets the keyboard.
    Writes,
}

/// See the module's words.
#[derive(Debug, Default)]
pub struct Front {
    dive: Option<Dive>,
    /// Fleet's own chat is in the map's place.
    talks: bool,
}

impl Front {
    /// Whether Fleet's own chat is in the map's place.
    pub fn talks(&self) -> bool {
        self.talks
    }

    /// Whose page is in front of the map, also on its way out.
    pub fn inside(&self) -> Option<&Inside> {
        self.dive.as_ref().map(|dive| &dive.inside)
    }

    /// The same, while the user is in there.
    pub fn dived(&self) -> Option<&Inside> {
        let dive = self.dive.as_ref().filter(|dive| !dive.leaves);
        dive.map(|dive| &dive.inside)
    }

    /// Whether the page is where it belongs and can be built.
    pub fn has_landed(&self) -> bool {
        self.dive.as_ref().is_some_and(|dive| dive.landed)
    }

    /// Whether the map can be seen.
    pub fn is_map_seen(&self) -> bool {
        self.dive
            .as_ref()
            .is_none_or(|dive| !dive.landed || dive.leaves)
    }

    pub fn look(&self, now: f64) -> Look {
        let dive = self.dive.as_ref();
        dive.map_or(Look::NONE, |dive| dive.look(now))
    }

    /// The point of the view that the map gets larger around.
    pub fn zooms_at(&self) -> Option<Point> {
        Some(self.dive.as_ref()?.zoom?.at)
    }

    /// Where the camera is, with how far it is into what the user dives into.
    pub fn camera<R: Fn(&str, bool) -> f64>(&self, stage: &Stage<R>) -> (f64, f64, f64) {
        let (x, y, s) = stage.map.camera();
        let Some((left, top)) = self.zooms_at() else {
            return (x, y, s);
        };
        let k = self.look(stage.now()).scale;
        (left + (x - left) * k, top + (y - top) * k, s * k)
    }

    /// Dives into an agent or into Fleet's conversation. From one agent's page
    /// to another's only what is on it changes. False when the user is in there
    /// already.
    pub fn dive<R: Fn(&str, bool) -> f64>(&mut self, stage: &mut Stage<R>, inside: Inside) -> bool {
        if self.dived() == Some(&inside) {
            return false;
        }
        let (now, is_still) = (stage.now(), stage.is_reduced());
        let is_seen = self.is_map_seen();
        let between_agents = matches!(
            (self.dived(), &inside),
            (Some(Inside::Agent(_)), Inside::Agent(_))
        );
        if let Some(dive) = self.dive.as_mut().filter(|_| between_agents) {
            dive.inside = inside.clone();
            dive.changed = (!is_still).then_some(now);
        } else {
            self.dive = Some(Dive {
                zoom: zoom_into(stage, &inside).filter(|_| is_seen && !is_still),
                inside: inside.clone(),
                since: now,
                changed: None,
                leaves: false,
                landed: is_still,
                is_still,
            });
        }
        // Behind the page it stays as it is.
        stage.map.set_behind(true);
        stage.set_hover(None);
        // What a message or a key is for is what is in front.
        let node = inside.node();
        let is_there = stage.motion.at(&node).is_some();
        if stage.selection.current() != Some(&node) && (is_there || inside == Inside::Fleet) {
            stage.choose(Some(node));
        }
        stage.redraw();
        stage.wake();
        true
    }

    /// Goes back to the map. False when the user is there.
    pub fn surface<R: Fn(&str, bool) -> f64>(&mut self, stage: &mut Stage<R>) -> bool {
        let Some(inside) = self.dived().cloned() else {
            return false;
        };
        if stage.is_reduced() {
            return self.end(stage);
        }
        let (zoom, now) = (zoom_into(stage, &inside), stage.now());
        if let Some(dive) = &mut self.dive {
            dive.zoom = zoom;
            dive.since = now;
            dive.leaves = true;
            dive.is_still = false;
        }
        stage.redraw();
        stage.wake();
        true
    }

    /// The map is there again at once. False when it was.
    pub fn end<R: Fn(&str, bool) -> f64>(&mut self, stage: &mut Stage<R>) -> bool {
        let was_inside = self.dive.take().is_some();
        if was_inside {
            stage.map.set_behind(self.talks);
            stage.redraw();
            // The camera catches up with what it missed.
            stage.wake();
        }
        was_inside
    }

    /// The sessions on the map are others: the page of one that is gone closes.
    pub fn keep<R: Fn(&str, bool) -> f64>(
        &mut self,
        stage: &mut Stage<R>,
        is_known: impl Fn(&str) -> bool,
    ) {
        let agent = self.inside().and_then(Inside::agent);
        if agent.is_some_and(|id| !is_known(id)) {
            self.end(stage);
        }
    }

    /// Fleet's own chat takes the map's place, or gives it back. False when that
    /// is so already.
    pub fn set_talking<R: Fn(&str, bool) -> f64>(
        &mut self,
        stage: &mut Stage<R>,
        talks: bool,
    ) -> bool {
        if self.talks == talks {
            return false;
        }
        self.end(stage);
        self.talks = talks;
        stage.map.set_behind(talks);
        stage.redraw();
        stage.wake();
        true
    }

    /// Moves the map and the dive on by a frame. False once nothing moves any
    /// more.
    pub fn frame<R: Fn(&str, bool) -> f64>(&mut self, stage: &mut Stage<R>) -> bool {
        let dives = self.advance(stage);
        let is_busy = stage.frame();
        if dives {
            stage.stay_awake();
        }
        dives || is_busy
    }

    fn advance<R: Fn(&str, bool) -> f64>(&mut self, stage: &mut Stage<R>) -> bool {
        let now = stage.now();
        let Some(dive) = &mut self.dive else {
            return false;
        };
        let is_changing = dive.changed.is_some_and(|at| now - at < CHANGES);
        if !is_changing {
            dive.changed = None;
        }
        if now - dive.since < dive.takes() {
            return true;
        }
        if dive.leaves {
            return self.end(stage);
        }
        dive.landed = true;
        is_changing
    }

    /// A key was pressed inside, by what it types and by its name where that says
    /// more. What moves the map means nothing there. One that only `repeats`
    /// answers nothing: the next question may have come. `asks_for_one` when
    /// the agent there asks for one of several answers.
    pub fn key<R: Fn(&str, bool) -> f64>(
        &mut self,
        stage: &mut Stage<R>,
        typed: &str,
        name: &str,
        repeats: bool,
        asks_for_one: bool,
    ) -> Does {
        let Some(inside) = self.dived().cloned() else {
            return Does::Nothing;
        };
        let agent = inside.agent();
        let mut does = Does::Done;
        match (typed, agent) {
            ("n", _) => stage.step_waiting(true),
            ("N", _) => stage.step_waiting(false),
            ("h" | "H", _) => {
                self.surface(stage);
                stage.choose(Some(Node::Hub));
            }
            ("/", _) => {
                self.surface(stage);
                return Does::Finds;
            }
            ("a" | "A" | "d" | "D" | "i" | "I" | "r" | "R", _) if repeats => {}
            ("a" | "A" | "d" | "D", Some(id)) => {
                does = Does::Answers {
                    id: id.to_owned(),
                    allows: matches!(typed, "a" | "A"),
                };
            }
            ("i" | "I", Some(_)) => does = Does::Workspace,
            ("r" | "R", _) => does = Does::Writes,
            (digit, agent) if matches!(digit.as_bytes(), [b'1'..=b'9']) => {
                // An agent's question is answered on its own page.
                if agent.is_some() && asks_for_one {
                    does = Does::Writes;
                } else {
                    stage.numbered(usize::from(digit.as_bytes()[0] - b'0'));
                }
            }
            _ if name == "enter" => {
                if repeats {
                    return Does::Done;
                }
                does = Does::Writes;
            }
            _ => return Does::Nothing,
        }
        stage.keyboard = true;
        stage.redraw();
        does
    }
}

/// How the camera would go into something. `None` when it isn't to be seen on
/// the map.
fn zoom_into<R: Fn(&str, bool) -> f64>(stage: &Stage<R>, inside: &Inside) -> Option<Zoom> {
    let node = inside.node();
    let at = stage
        .place(&node)
        .filter(|_| stage.motion.is_shown(&node))?;
    let (x, y, s) = stage.map.camera();
    let (w, h) = (at.w * s, (at.h * s).min(HEAD));
    let view = stage.field();
    let fills = (view.w / w).min(view.h / h);
    Some(Zoom {
        at: (at.x * s + x + w / 2.0, at.y * s + y + h / 2.0),
        scale: fills.clamp(ZOOM.0, ZOOM.1),
    })
}
