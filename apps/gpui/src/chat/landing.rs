//! A chat with nothing in it yet has the composer in the middle of the page,
//! under a line of its own. It docks to the page's end with the first message
//! (`chat/landing-layout.ts`).

use std::time::{Duration, Instant};

use fleetify_tokens::motion::easing;
use gpui::{div, prelude::*, px, relative, App, Div, FontWeight, Window};

use super::header;
use crate::assets::system_ui;
use crate::theme::{curve, Palette};
use crate::ui::text::label;

/// How long the way to the page's end or back takes.
const DOCKS: Duration = Duration::from_millis(300);
/// How long the line over the composer takes to go or to come.
const FADES: Duration = Duration::from_millis(250);
/// How wide the place of the composer is in the middle of a page, and at the
/// end of one.
const PLACE: (f32, f32) = (720.0, 2000.0);
/// What is free at each side in it in the middle.
const ASIDE: f32 = 24.0;
/// The line, what is free under it, and how high its place can be.
const LINE: f32 = 32.0;
const UNDER: f32 = 18.0;
const HIGHEST: f32 = 80.0;

/// Where a composer belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the middle of the page, under a greeting.
    Middle,
    /// At the end of the page, as wide as that lets it be.
    End,
    /// At the end of Fleet's map, as wide as in the middle.
    Map,
}

impl Place {
    pub fn of_chat(is_landing: bool) -> Self {
        if is_landing {
            Self::Middle
        } else {
            Self::End
        }
    }
}

/// Where the composer is, and where it goes.
#[derive(Clone, Copy)]
pub struct Landing {
    place: Place,
    /// Where it was when it set out: at 1 it is at the page's end.
    from: Now,
    since: Option<Instant>,
}

/// Where the composer is at one moment.
#[derive(Clone, Copy)]
pub struct Now {
    /// How much of the way to the page's end is behind it.
    pub docked: f32,
    /// How much of the greeting over it shows.
    pub shows: f32,
    /// How much of the width it has at the page's end that it gets.
    wide: f32,
}

impl Now {
    fn at(place: Place) -> Self {
        let (docked, shows, wide) = match place {
            Place::Middle => (0.0, 1.0, 0.0),
            Place::End => (1.0, 0.0, 1.0),
            Place::Map => (1.0, 0.0, 0.0),
        };
        Self {
            docked,
            shows,
            wide,
        }
    }

    fn towards(self, to: Self, passed: Duration) -> Self {
        let part = |whole: Duration| {
            let time = passed.as_secs_f32() / whole.as_secs_f32();
            curve(easing::EASE)(time.min(1.0))
        };
        Self {
            docked: self.docked + (to.docked - self.docked) * part(DOCKS),
            shows: self.shows + (to.shows - self.shows) * part(FADES),
            wide: self.wide + (to.wide - self.wide) * part(DOCKS),
        }
    }
}

impl Landing {
    /// It is where it belongs.
    pub fn new(place: Place) -> Self {
        Self {
            place,
            from: Now::at(place),
            since: None,
        }
    }

    /// Whether the composer is in the middle of the page, or on its way there.
    pub fn is_landed(&self) -> bool {
        self.place == Place::Middle
    }

    fn here(&self) -> Now {
        let to = Now::at(self.place);
        self.since
            .map_or(to, |since| self.from.towards(to, since.elapsed()))
    }

    /// Where the composer is now. It sets out if that isn't where it belongs.
    pub fn now(&mut self, place: Place, window: &mut Window, cx: &App) -> Now {
        if self.place != place {
            self.from = self.here();
            self.place = place;
            self.since = Some(Instant::now());
        }
        let is_there = self.since.is_none_or(|since| since.elapsed() >= DOCKS);
        if is_there || cx.reduce_motion() {
            self.since = None;
        } else {
            window.request_animation_frame();
        }
        self.here()
    }
}

/// A part of the page that takes `share` of what is free in it.
pub fn share(share: f32) -> Div {
    let mut part = div().flex_basis(px(0.0)).min_h_0();
    part.style().flex_grow = Some(share);
    part.style().flex_shrink = Some(1.0);
    part
}

impl Now {
    /// How wide a page the composer thinks it is in.
    pub fn composer_room(self, page: f32) -> f32 {
        let (middle, end) = PLACE;
        let place = page.min(middle + (end - middle) * self.wide);
        place - 2.0 * ASIDE * (1.0 - self.wide)
    }

    /// How much of what is free the messages get.
    pub fn transcript(self) -> f32 {
        self.docked
    }

    /// What is over the composer besides the messages: the header's height,
    /// what is free, and the greeting.
    pub fn above(self, greeting: Greeting) -> Option<[Div; 3]> {
        let up = 1.0 - self.docked;
        if up <= 0.0 {
            return None;
        }
        let shown = div()
            .relative()
            .top(px(-6.0 * self.docked))
            .w_full()
            .flex()
            .justify_center()
            .opacity(self.shows)
            .child(greeting.shown);
        let height = greeting.height.min(greeting.highest * up);
        Some([
            div().flex_none().h(px(header::HEIGHT * up)),
            share(up),
            div()
                .flex_none()
                .w_full()
                .h(px(height))
                .overflow_hidden()
                .child(shown),
        ])
    }

    /// What is free under it.
    pub fn below(self) -> Option<Div> {
        let up = 1.0 - self.docked;
        (up > 0.0).then(|| share(up))
    }
}

/// What stands over a composer in the middle of a page.
pub struct Greeting {
    pub shown: Div,
    pub height: f32,
    /// How high its place can be.
    pub highest: f32,
}

/// What a new session is greeted with.
pub fn headline(palette: Palette, cx: &App) -> Greeting {
    Greeting {
        shown: title("What are we working on?", palette, cx),
        height: LINE + UNDER,
        highest: HIGHEST,
    }
}

/// The large line of a greeting.
pub fn title(says: &'static str, palette: Palette, cx: &App) -> Div {
    div()
        .font_family(system_ui(cx))
        .text_size(px(28.0))
        .line_height(relative(1.15))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(says).spacing(-0.028))
}
