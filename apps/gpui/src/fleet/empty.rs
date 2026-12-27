//! Fleet's map before there is an agent on it (`EmptyFleetMap` in
//! `chat/landing-extras.tsx`): the programs that this computer has on the left,
//! ways to start on the right.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_viewmodel::agents::Kind;
use fleetify_viewmodel::draft::Source;
use fleetify_viewmodel::settings::providers::Scan;
use gpui::{
    canvas, div, fill, point, prelude::*, px, relative, size, AnyElement, Bounds, ContentMask,
    Context, Entity, EventEmitter, FontWeight, Pixels, Render, Task, Window,
};
use tokio::sync::watch;

use super::overlay::mark;
use crate::assets::{system_ui, Icon};
use crate::launch::way_in::{shows, Page, Part as Built, WayIn};
use crate::settings::redrawn_by;
use crate::state::AppState;
use crate::theme::{hsla, mixed, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

/// What stays free under it for the composer.
const UNDER: f32 = 118.0;
/// Between the name in the middle and either side.
const APART: f32 = 168.0;
/// How far the lines keep from the name.
const CLEAR: f32 = 14.0;
/// How long the lines are that go to each item.
const BRANCH: f32 = 28.0;
const QUICK: Duration = Duration::from_millis(150);
/// How far from its place an item is on the way in.
const COMES_FROM: f32 = 10.0;

/// A way to start.
pub(super) struct Start {
    pub name: &'static str,
    pub icon: Icon,
    /// What it writes for the user. Without that it opens a new session.
    text: Option<&'static str>,
}

pub(super) static STARTS: [Start; 4] = [
    Start {
        name: "Open a project",
        icon: Icon::FolderOpen,
        text: None,
    },
    Start {
        name: "Fix a bug",
        icon: Icon::Bug,
        text: Some("Fix the bug where "),
    },
    Start {
        name: "Build a feature",
        icon: Icon::Plus,
        text: Some("Build "),
    },
    Start {
        name: "Review my changes",
        icon: Icon::Check,
        text: Some("Review my uncommitted changes and tell me what to fix."),
    },
];

/// The user picked a way to start, which begins the message like this.
pub struct Begins(pub &'static str);

/// Does what `start` is for.
pub(super) fn begin<V: EventEmitter<Begins>>(
    start: &Start,
    state: &Entity<AppState>,
    cx: &mut Context<V>,
) {
    match start.text {
        Some(text) => cx.emit(Begins(text)),
        None => state.update(cx, |state, cx| state.new_session_from(Source::Local, cx)),
    }
}

/// A program that this computer has.
pub(super) struct Installed {
    pub id: String,
    pub name: String,
    pub is_signed_out: bool,
}

/// The programs that were found, in the order that the settings have.
pub(super) fn installed(state: &AppState, scan: &Scan) -> Vec<Installed> {
    let programs = state.lineup().agents.iter();
    let programs = programs.filter(|agent| agent.spec.kind == Kind::Cli);
    let found = programs.filter_map(|agent| {
        let found = scan.of(&agent.spec.id).filter(|found| found.installed)?;
        Some(Installed {
            id: agent.spec.id.clone(),
            name: agent.spec.display_name.clone(),
            is_signed_out: found.auth_required && !found.authenticated,
        })
    });
    found.collect()
}

pub struct Empty {
    state: Entity<AppState>,
    scan: watch::Receiver<Scan>,
    places: Rc<RefCell<Places>>,
    _redrawn: Task<()>,
}

impl EventEmitter<Begins> for Empty {}

/// Where what the lines join was drawn.
#[derive(Default)]
struct Places {
    name: Bounds<Pixels>,
    left: Vec<Bounds<Pixels>>,
    right: Vec<Bounds<Pixels>>,
}

#[derive(Clone, Copy)]
enum Part {
    Name,
    Left,
    Right,
}

impl Empty {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let setup = state.read(cx).setup.clone();
        setup.look(false);
        let scan = setup.scan();
        Self {
            _redrawn: redrawn_by(scan.clone(), cx),
            state,
            scan,
            places: Rc::default(),
        }
    }

    /// Notes where the element is that this goes into, for the lines.
    fn noted(&self, part: Part) -> impl IntoElement {
        let places = self.places.clone();
        let note = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut gpui::App| {
            let mut places = places.borrow_mut();
            match part {
                Part::Name => places.name = bounds,
                Part::Left => places.left.push(bounds),
                Part::Right => places.right.push(bounds),
            }
        };
        canvas(note, |_, (), _, _| ()).absolute().inset_0()
    }

    /// The programs that were found.
    fn agents(&self, palette: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let scan = self.scan.borrow();
        if scan.agents.is_none() {
            return Vec::new();
        }
        let found = installed(self.state.read(cx), &scan);
        let small = |text: &str| {
            div()
                .text_size(px(11.5))
                .line_height(px(17.25))
                .font_weight(FontWeight::NORMAL)
                .text_color(palette.dim())
                .child(label(text.to_owned()))
        };
        let pill = || {
            div()
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .h(px(34.0))
                .pl(px(10.0))
                .pr(px(14.0))
                .gap(px(9.0))
                .rounded(px(17.0))
                .text_size(px(12.5))
                .line_height(px(18.75))
                .font_weight(FontWeight::MEDIUM)
        };
        let colors = &palette.theme.color;
        let shown: Vec<_> = found
            .into_iter()
            .map(|agent| {
                let (color, says) = if agent.is_signed_out {
                    (palette.med(), "Sign in")
                } else {
                    (palette.high(), "Ready")
                };
                pill()
                    .bg(mixed(colors.surface.card, colors.text.primary, 0.04))
                    .shadow(vec![palette.ring(palette.fg(0.09), true)])
                    .text_color(color)
                    .child(div().opacity(0.85).child(logo(agent.id, 16.0).grey()))
                    .child(label(agent.name))
                    .child(small(says))
                    .into_any_element()
            })
            .collect();
        if !shown.is_empty() {
            return shown;
        }
        let none = pill()
            .border_1()
            .border_dashed()
            .border_color(palette.fg(0.16))
            .pl(px(9.0))
            .pr(px(13.0))
            .text_color(palette.dim())
            .child(label("No agent installed yet"))
            .child(small("Settings → Agents"));
        vec![none.into_any_element()]
    }

    fn start(
        &self,
        start: &'static Start,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        window.with_id(start.name, |window| {
            let hover = Hover::of("hover", window, cx);
            let is_on = hover.is_on(cx);
            let color = if is_on { palette.high() } else { palette.med() };
            let color = faded("color", color, QUICK, window, cx);
            let wash = palette.fg(if is_on { 0.05 } else { 0.0 });
            let wash = faded("wash", wash, QUICK, window, cx);
            let button = pressable(start.name, start.name);
            ringed(button, "start", 16.0, window, cx)
                .flex_none()
                .h(px(32.0))
                .pl(px(10.0))
                .pr(px(13.0))
                .gap(px(8.0))
                .rounded(px(16.0))
                .border_1()
                .when(!is_on, |button| button.border_dashed())
                .border_color(palette.fg(0.18))
                .bg(wash)
                .font_family(system_ui(cx))
                .text_size(px(12.5))
                .line_height(px(12.5))
                .text_color(color)
                .on_hover(hover.listen())
                .child(
                    div()
                        .text_color(palette.dim())
                        .child(icon(start.icon, 13.0).stroke(1.8)),
                )
                .child(label(start.name).spacing(-0.006))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let state = this.state.clone();
                    begin(start, &state, cx);
                }))
        })
    }

    /// The lines from the name to what is on either side, as far as they are
    /// `drawn`.
    fn wires(&self, drawn: f32, palette: Palette) -> impl IntoElement {
        let places = self.places.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let places = places.take();
                let wide = bounds.size.width * drawn;
                let bounds = Bounds::centered_at(bounds.center(), size(wide, bounds.size.height));
                let paint = |window: &mut Window| {
                    let line = Line {
                        pixel: px(1.0 / window.scale_factor()),
                        color: palette.fg(0.14),
                        is_dashed: false,
                    };
                    let middle = places.name.center().y;
                    let edges = places.left.iter().map(|item| item.right());
                    if let Some(edge) = edges.reduce(Pixels::max) {
                        let spine = edge + px(BRANCH);
                        let from = places.name.left() - px(CLEAR);
                        line.across(from, spine + px(1.0), middle, window);
                        line.down(spine, middle, &places.left, window);
                        for item in &places.left {
                            line.across(spine, item.right(), item.center().y, window);
                        }
                    }
                    let line = Line {
                        color: palette.fg(0.17),
                        is_dashed: true,
                        ..line
                    };
                    let edges = places.right.iter().map(|item| item.left());
                    if let Some(edge) = edges.reduce(Pixels::min) {
                        let spine = edge - px(BRANCH);
                        let from = places.name.right() + px(CLEAR);
                        line.across(from, spine, middle, window);
                        line.down(spine, middle, &places.right, window);
                        for item in &places.right {
                            line.across(spine + px(1.0), item.left(), item.center().y, window);
                        }
                    }
                };
                window.with_content_mask(Some(ContentMask { bounds }), paint);
            },
        )
        .absolute()
        .inset_0()
    }
}

/// How a line is drawn: a pixel of CSS wide, along whole pixels.
#[derive(Clone, Copy)]
struct Line {
    /// One of the screen's.
    pixel: Pixels,
    color: gpui::Hsla,
    is_dashed: bool,
}

impl Line {
    /// The parts that a line of `long` is drawn in: where each starts, and how
    /// long it is.
    fn parts(self, long: Pixels) -> impl Iterator<Item = (Pixels, Pixels)> {
        const DASH: f32 = 3.0;
        const STEP: f32 = 8.0;
        let step = if self.is_dashed { px(STEP) } else { long };
        let part = if self.is_dashed { px(DASH) } else { long };
        let count = if long > px(0.0) {
            (long / step).ceil() as usize
        } else {
            0
        };
        (0..count).map(move |nth| {
            let start = step * nth as f32;
            (start, part.min(long - start))
        })
    }

    fn on_pixel(self, at: Pixels) -> Pixels {
        self.pixel * (at / self.pixel).floor()
    }

    fn across(self, from: Pixels, to: Pixels, y: Pixels, window: &mut Window) {
        let y = self.on_pixel(y);
        let onward = if to < from { -1.0 } else { 1.0 };
        for (start, long) in self.parts((to - from).abs()) {
            let (one, other) = (from + start * onward, from + (start + long) * onward);
            let left = self.on_pixel(one.min(other));
            let right = self.on_pixel(one.max(other));
            let at = Bounds::new(point(left, y), size(right - left, px(1.0)));
            window.paint_quad(fill(at, self.color));
        }
    }

    /// Along all of `items`, and to `middle` if that is past them.
    fn down(self, x: Pixels, middle: Pixels, items: &[Bounds<Pixels>], window: &mut Window) {
        let ys = || items.iter().map(|item| item.center().y).chain([middle]);
        let top = ys().fold(middle, Pixels::min);
        let bottom = ys().fold(middle, Pixels::max) + px(1.0);
        let x = self.on_pixel(x);
        for (start, long) in self.parts(bottom - top) {
            let one = self.on_pixel(top + start);
            let other = self.on_pixel(top + start + long);
            let at = Bounds::new(point(x, one), size(px(1.0), other - one));
            window.paint_quad(fill(at, self.color));
        }
    }
}

impl Render for Empty {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let starts = STARTS.iter();
        let starts: Vec<_> = starts
            .map(|start| self.start(start, palette, window, cx).into_any_element())
            .collect();
        let way = self.state.read(cx).way_in.clone();
        // Each comes in when its line is there.
        let coming = |items: Vec<AnyElement>, part: Part| {
            let from = if matches!(part, Part::Left) {
                1.0
            } else {
                -1.0
            };
            let items = items.into_iter().enumerate().map(|(nth, item)| {
                let shown = shows(way.as_ref(), Built::Item(nth), window);
                let along = shows(way.as_ref(), Built::ItemMove(nth), window);
                let moved = div().relative().left(px(COMES_FROM * from * (1.0 - along)));
                div()
                    .relative()
                    .flex_none()
                    .child(self.noted(part))
                    .child(moved.opacity(shown).child(item))
            });
            items.collect::<Vec<_>>()
        };
        let title = div()
            .mb(px(2.0))
            .text_size(px(11.0))
            .line_height(px(16.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.dim())
            .opacity(shows(way.as_ref(), Built::Title, window))
            .child(label("Your agents"));
        let side = || div().flex_1().flex().flex_col().gap(px(14.0));
        let left = side()
            .items_end()
            .child(title)
            .children(coming(self.agents(palette, cx), Part::Left));
        let has_landed = way.as_ref().is_none_or(WayIn::has_landed);
        let name = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(self.noted(Part::Name))
            .children(way.as_ref().map(|way| way.lands_on(Page::Empty)))
            .opacity(if has_landed { 1.0 } else { 0.0 })
            .child(mark(30.0, hsla(palette.theme.color.text.primary)))
            .child(
                div()
                    .font_family(system_ui(cx))
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(24.0))
                    .line_height(px(24.0))
                    .text_color(hsla(palette.theme.color.text.primary))
                    .child(label("Fleetify").spacing(-0.026)),
            );
        const WIDE: f32 = 300.0;
        let says = "Talk to Fleetify. It starts the agents, keeps them moving and asks you \
                    when it needs you.";
        let says = div()
            .absolute()
            .top(relative(1.0))
            .left_0()
            .right_0()
            .pt(px(12.0))
            .flex()
            .justify_center()
            .opacity(shows(way.as_ref(), Built::Words, window))
            .child(
                div()
                    .flex_none()
                    .w(px(WIDE))
                    .text_size(px(13.5))
                    .line_height(relative(1.5))
                    .text_center()
                    .text_color(palette.dim())
                    .child(paragraph(says).in_room_of(WIDE)),
            );
        let core = div()
            .relative()
            .flex_none()
            .mx(px(APART))
            .child(name)
            .child(says);
        let right = side().items_start().children(coming(starts, Part::Right));
        let drawn = shows(way.as_ref(), Built::Wires, window);
        div().size_full().relative().child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom(px(UNDER))
                .flex()
                .items_center()
                .px(px(32.0))
                .child(left)
                .child(core)
                .child(right)
                .child(self.wires(drawn, palette)),
        )
    }
}
