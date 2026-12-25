//! The way from the first set-up into the app (`onboarding/entry-lockup.tsx`):
//! the lockup at the top of the set-up comes to the middle a little larger,
//! the app's window opens around it, then it settles into its place on Fleet's
//! page, and the page builds under it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use gpui::{canvas, div, point, prelude::*, px, Bounds, Div, Pixels, Point, Size, Window};

use super::setup::HEAD;
use super::welcome::{lockup, Lockup};
use crate::theme::{curve, Palette};

/// How much larger the lockup is in the middle.
const LARGER: f32 = 1.45;
/// How long it takes to the middle, after which the app's window opens.
pub const CENTRES: Duration = Duration::from_millis(620);
/// How long it rests there at the least, and at the most if the page isn't there.
const RESTS: Duration = Duration::from_millis(500);
const WAITS: Duration = Duration::from_secs(4);
const SETTLES: Duration = Duration::from_millis(720);
/// How long what lies over the app takes to go.
const CLEARS: Duration = Duration::from_millis(360);
/// How long the page builds: once the lockup is on it, or from the start if it
/// has no place there.
const BUILDS: Duration = Duration::from_millis(1900);
const BUILDS_MAP: Duration = Duration::from_millis(560);
const BUILDS_ALONE: Duration = Duration::from_millis(1250);

/// Which of Fleet's pages the lockup is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The one without an agent, which builds from the lockup.
    Empty,
    Map,
}

/// Where the lockup goes in the end.
#[derive(Clone, Copy)]
enum Place {
    Unknown,
    /// Onto the page's own.
    On(Bounds<Pixels>, Page),
    /// The page has none: it fades where it is.
    Nowhere,
}

/// What of the app comes in on its own.
#[derive(Clone, Copy)]
pub enum Part {
    Sidebar,
    Header,
    Composer,
    /// How far the composer is on its way up.
    ComposerRise,
    /// The lines from the name to either side.
    Wires,
    /// What a side is called.
    Title,
    /// What is on either side, counted from the top.
    Item(usize),
    ItemMove(usize),
    /// The words under the name.
    Words,
}

/// How far the way in is. The parts of the app ask it how much of them shows.
#[derive(Clone)]
pub struct WayIn(Rc<Steps>);

struct Steps {
    /// When the app's window opened.
    since: Instant,
    place: Cell<Place>,
    /// When the lockup began to settle, and the page to build.
    builds: Cell<Option<Instant>>,
    has_landed: Cell<bool>,
}

impl WayIn {
    pub fn new() -> Self {
        Self(Rc::new(Steps {
            since: Instant::now(),
            place: Cell::new(Place::Unknown),
            builds: Cell::new(None),
            has_landed: Cell::new(false),
        }))
    }

    /// To put into the page's own lockup, to know its place. That can still
    /// move and grow while the lockup is on its way there.
    pub fn lands_on(&self, page: Page) -> impl IntoElement {
        let way = self.clone();
        let note = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut gpui::App| {
            let goes_there = matches!(way.0.place.get(), Place::On(_, to) if to == page);
            if way.0.builds.get().is_none() || (goes_there && !way.has_landed()) {
                way.0.place.set(Place::On(bounds, page));
            }
        };
        canvas(note, |_, (), _, _| ()).absolute().inset_0()
    }

    /// The page that shows has no lockup.
    pub fn lands_nowhere(&self) {
        if self.0.builds.get().is_none() {
            self.0.place.set(Place::Nowhere);
        }
    }

    /// Whether the lockup is on the page's own, which shows from then on.
    pub fn has_landed(&self) -> bool {
        self.0.has_landed.get()
    }

    fn built_for(&self) -> Option<Duration> {
        self.0.builds.get().map(|since| since.elapsed())
    }

    /// Whether the page builds from the lockup.
    fn builds_from_it(&self) -> bool {
        matches!(self.0.place.get(), Place::On(_, Page::Empty))
    }

    pub fn is_over(&self) -> bool {
        let takes = match self.0.place.get() {
            Place::On(_, Page::Empty) => SETTLES + BUILDS,
            Place::On(_, Page::Map) => SETTLES + BUILDS_MAP,
            Place::Unknown | Place::Nowhere => BUILDS_ALONE,
        };
        self.built_for().is_some_and(|built| built >= takes)
    }

    /// Goes on to the next step when it is time. All of the window is drawn anew
    /// for it, as the parts aren't while they wait.
    pub fn step(&self, window: &mut Window, cx: &mut gpui::App) {
        let steps = &self.0;
        let waited = steps.since.elapsed();
        let goes_on = match steps.builds.get() {
            None => {
                let is_there = !matches!(steps.place.get(), Place::Unknown);
                let begins = (is_there && waited >= RESTS) || waited >= WAITS;
                if begins {
                    steps.builds.set(Some(Instant::now()));
                }
                begins
            }
            Some(since) => {
                let lands = !steps.has_landed.get() && since.elapsed() >= SETTLES;
                if lands {
                    steps.has_landed.set(true);
                }
                lands
            }
        };
        if goes_on {
            window.defer(cx, |window, _| window.refresh());
        }
    }

    /// How much of `part` shows in this frame.
    pub fn shows(&self, part: Part, window: &Window) -> f32 {
        let Some(built) = self.built_for() else {
            return 0.0;
        };
        let (begins, takes, easing) = part.times(self.builds_from_it());
        let time = (built.as_secs_f32() - begins) / takes;
        if time < 1.0 {
            window.request_animation_frame();
        }
        curve(easing)(time.clamp(0.0, 1.0))
    }

    /// How much what lies over the app still shows.
    pub fn covers(&self) -> f32 {
        let built = self.built_for().unwrap_or_default();
        let time = built.as_secs_f32() / CLEARS.as_secs_f32();
        1.0 - curve(easing::EMPHASIZED)(time.min(1.0))
    }

    /// The lockup, until it is where it belongs.
    pub fn lockup(&self, palette: Palette, window: &Window) -> Option<Div> {
        let middle = middle_of(window.viewport_size());
        let built = self.built_for().unwrap_or_default().as_secs_f32();
        match self.0.place.get() {
            Place::On(..) if self.has_landed() => None,
            Place::On(bounds, page) => {
                let along = curve(easing::GLIDE)((built / SETTLES.as_secs_f32()).min(1.0));
                let end = match page {
                    Page::Empty => Lockup::SMALL,
                    Page::Map => Lockup::MAP,
                };
                let end = end.times(bounds.size.height / px(end.mark));
                let size = Lockup::SMALL.times(LARGER).towards(end, along);
                let at = middle + (bounds.center() - middle) * along;
                Some(at_middle(at, size, palette))
            }
            Place::Unknown | Place::Nowhere => {
                let size = Lockup::SMALL.times(LARGER);
                Some(at_middle(middle, size, palette).opacity(self.covers()))
            }
        }
    }
}

impl Part {
    /// When it begins to come in, in seconds, how long it takes and how it
    /// moves: after the lines if the page `builds` from the lockup, else at once.
    fn times(self, builds: bool) -> (f32, f32, CubicBezier) {
        const FADES: CubicBezier = easing::EMPHASIZED;
        const MOVES: CubicBezier = easing::GLIDE;
        let after = |nth: usize| 0.85 + 0.08 * nth as f32;
        match self {
            Self::Sidebar | Self::Header if builds => (1.45, 0.6, FADES),
            Self::Sidebar | Self::Header => (0.6, 0.5, FADES),
            Self::Composer => (if builds { 1.35 } else { 0.53 }, 0.42, FADES),
            Self::ComposerRise => (if builds { 1.35 } else { 0.53 }, 0.6, MOVES),
            Self::Wires => (0.5, 0.9, easing::STANDARD),
            Self::Title => (0.85, 0.45, FADES),
            Self::Item(nth) => (after(nth), 0.45, FADES),
            Self::ItemMove(nth) => (after(nth), 0.7, MOVES),
            Self::Words => (1.15, 0.6, FADES),
        }
    }
}

fn middle_of(window: Size<Pixels>) -> Point<Pixels> {
    point(window.width / 2.0, window.height / 2.0)
}

/// The set-up's lockup, this long after it began to go to the middle.
pub fn to_middle(time: Duration, palette: Palette, window: &Window) -> Div {
    let along = (time.as_secs_f32() / CENTRES.as_secs_f32()).min(1.0);
    if along < 1.0 {
        window.request_animation_frame();
    }
    let along = curve(easing::GLIDE)(along);
    let middle = middle_of(window.viewport_size());
    let from = px(HEAD / 2.0);
    let at = point(middle.x, from + (middle.y - from) * along);
    let size = Lockup::SMALL.times(1.0 + (LARGER - 1.0) * along);
    at_middle(at, size, palette)
}

/// The lockup around `at`.
fn at_middle(at: Point<Pixels>, size: Lockup, palette: Palette) -> Div {
    /// Room enough around it.
    const HALF: f32 = 200.0;
    div()
        .absolute()
        .left(at.x - px(HALF))
        .top(at.y - px(HALF))
        .size(px(2.0 * HALF))
        .flex()
        .items_center()
        .justify_center()
        .child(lockup(size, palette))
}

/// How much of `part` shows in this frame: all of it when nobody is on the way.
pub fn shows(way: Option<&WayIn>, part: Part, window: &Window) -> f32 {
    way.map_or(1.0, |way| way.shows(part, window))
}
