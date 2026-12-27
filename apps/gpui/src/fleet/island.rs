//! The island at the top of the map: how the fleet stands, and in turn what
//! the user should know now (`fleet/fleet-island.tsx`, while it is closed). Its
//! frame is the dock's.
//!
//! The map calls for a new look at it with every frame it moves by. It is drawn
//! anew only when what it shows is another.

use std::time::{Duration, Instant};

use fleetify_desktop::system::on_the_clock;
use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::fleet::island::Fact;
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::passing::{self, Glance, Note};
use gpui::{
    canvas, div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, Context, Div,
    Entity, EventEmitter, FontWeight, Hsla, Render, SharedString, Stateful, Task,
    TransformationMatrix, Window,
};
use gpui_base::motion::transition;

use super::gauge::{fact_mark, fleetify, Rings, RINGS};
use super::overlay::mark;
use super::scene::{unix_now, Said, Scene};
use super::{colored, small_button, FIND};
use crate::assets::{system_ui, Icon};
use crate::settings::parts::filled;
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::button::{fading, pressable, Fades};
use crate::ui::icon::{icon, paint_svg};
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

pub const HEIGHT: f32 = 46.0;
/// Where the rings are in it.
pub const RINGS_AT: (f32, f32) = (9.0, (HEIGHT - RINGS) / 2.0);
/// How wide it is, and in a window of at most so many px.
const WIDTH: f32 = 560.0;
const NARROW: (f32, f32) = (1280.0, 460.0);

pub const ROW_COMES: Duration = Duration::from_millis(320);
const FACT_COMES: Duration = Duration::from_millis(550);
const FACT_GOES: Duration = Duration::from_millis(450);
const DIGIT_ROLLS: Duration = Duration::from_millis(420);
const HOVERS: Duration = Duration::from_millis(120);
const SWAPS: Duration = Duration::from_millis(160);
const CROSSFADE: CubicBezier = CubicBezier {
    x1: 0.4,
    y1: 0.0,
    x2: 0.2,
    y2: 1.0,
};
const SETTLES: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.8,
    x2: 0.2,
    y2: 1.0,
};

/// The letters of a fact, and how high a line of them is.
const FACT_TEXT: f32 = 10.5;
const FACT_LINE: f32 = 1.15;
const FACT_MOST: f32 = 210.0;
/// The least room for the facts, and the most of the line that they take.
const SLOT: (f32, f32) = (196.0, 0.46);

const BADGE: (u32, u32) = (0x00d9_534f, 0x00e5_605c);
const ARMED: u32 = 0x00f0_8a87;

pub struct Island {
    scene: Entity<Scene>,
    /// What it shows, and for how long.
    shows: passing::Island,
    /// Sees to what is due, at the time that comes with it.
    ticking: Option<(Instant, Task<()>)>,
}

/// What a press on it asks for.
pub enum Wants {
    /// The control centre.
    Open,
    /// To stay closed while the pointer is on it.
    Quiet,
}

impl EventEmitter<Wants> for Island {}

impl Island {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |this, _, cx| this.look(cx)).detach();
        cx.subscribe(&scene, |this, _, Said(what), cx| {
            let has_changed = this.shows.say(what.to_string(), Instant::now());
            this.settle(has_changed, cx);
        })
        .detach();
        let mut island = Self {
            scene,
            shows: passing::Island::default(),
            ticking: None,
        };
        island.look(cx);
        island
    }

    pub fn width(window: &Window) -> f32 {
        let (window_width, width) = NARROW;
        if f32::from(window.viewport_size().width) <= window_width {
            width
        } else {
            WIDTH
        }
    }

    /// It shows again, after the control centre.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        self.shows.come_back();
        cx.notify();
    }

    /// Whether Fleetify's mark breathes in the rings: that is drawn over the
    /// island, which it would have drawn anew all the time.
    pub fn breathes(&self) -> bool {
        self.shows.breathes()
    }

    // ── What it shows ──

    fn look(&mut self, cx: &mut Context<Self>) {
        let (at, now) = (unix_now(), Instant::now());
        let scene = self.scene.read(cx);
        let usage = scene.state.read(cx).usage();
        let sessions = scene.stage.sessions().iter().map(|session| &**session);
        let plans = usage.plans(sessions, at);
        let talk_of = |id: &str| {
            let chat = scene.chats.get(id)?;
            Some((&chat.shown.snapshot, &chat.trail))
        };
        let unread = scene.unread();
        let glance = Glance::of(&scene.stage, talk_of, &plans, unread, at, &on_the_clock);
        let has_news = self.shows.watch(&plans, at, &on_the_clock, now);
        let has_changed = self.shows.look(glance, now);
        self.settle(has_news || has_changed, cx);
    }

    /// Draws it anew if it changed, and waits for what is due next.
    fn settle(&mut self, has_changed: bool, cx: &mut Context<Self>) {
        if has_changed {
            cx.notify();
        }
        let due = self.shows.due();
        if due == self.ticking.as_ref().map(|(at, _)| *at) {
            return;
        }
        self.ticking = due.map(|at| {
            let ticks = cx.spawn(async move |this, cx| {
                let left = at.saturating_duration_since(Instant::now());
                cx.background_executor().timer(left).await;
                let _ = this.update(cx, |this, cx| {
                    this.ticking = None;
                    let has_changed = this.shows.tick(at.max(Instant::now()));
                    this.settle(has_changed, cx);
                });
            });
            (at, ticks)
        });
    }

    // ── The fleet, on the left ──

    fn rings(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let badge = self.shows.unread().map(|(count, says)| {
            let (rest, hovered) = BADGE;
            let badge = pressable("unread", says.clone())
                .absolute()
                .top(px(-3.0))
                .right(px(-5.0))
                .min_w(px(15.0))
                .h(px(15.0))
                .px(px(4.0))
                .justify_center()
                .rounded(px(8.0))
                .border_1()
                .border_color(hsla(palette.theme.color.surface.sidebar))
                .bg(colored(rest))
                .hover(|style| style.bg(colored(hovered)))
                .font_family(system_ui(cx))
                .font_weight(FontWeight::BOLD)
                .text_size(px(9.0))
                .line_height(relative(1.0))
                .text_color(gpui::white())
                .child(label(count).tabular())
                .on_click(cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.scene.update(cx, Scene::toggle_feed);
                }));
            titled(reached(badge), says)
        });
        let rings = Rings::of(self.shows.glance().counts, window, cx);
        let still = (!self.breathes()).then(|| fleetify(palette.high()));
        div()
            .relative()
            .flex_none()
            .size(px(RINGS))
            .child(rings.show(palette))
            .children(still)
            .children(badge)
    }

    /// The button around `words` that lets only the sessions in a state stay.
    fn filters(
        &self,
        state: NodeState,
        words: &str,
        shows: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_on = self.shows.glance().filter == Some(state);
        let title = if is_on { "Show every agent" } else { shows };
        let button = pressable(shows, words.to_owned())
            .min_w_0()
            .on_click(cx.listener(move |this, _, window, cx| {
                window.prevent_default();
                this.scene
                    .update(cx, |scene, cx| scene.filter_by(state, window, cx));
            }));
        titled(reached(button), title)
    }

    fn headline(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let counts = self.shows.glance().counts;
        let words = counts.headline();
        let line = div().flex().min_w_0().text_color(palette.high());
        if counts.working == 0 {
            return line
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label(words).spacing(-0.01).cut())
                .into_any_element();
        }
        let shows = "Show only the running ones";
        self.filters(NodeState::Working, &words, shows, cx)
            .child(label(words).spacing(-0.01).cut())
            .text_size(px(12.5))
            .text_color(palette.high())
            .into_any_element()
    }

    fn under(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let counts = self.shows.glance().counts;
        let line = div()
            .flex()
            .min_w_0()
            .gap(px(5.0))
            .text_size(px(11.5))
            .text_color(palette.dim());
        if counts.needs + counts.failed == 0 {
            return line.child(label(counts.quiet_line()).cut());
        }
        let parts = [
            (
                NodeState::Needs,
                counts.needs,
                counts.needs_you(),
                "Show only the ones that need you",
            ),
            (
                NodeState::Failed,
                counts.failed,
                format!("{} failed", counts.failed),
                "Show only the failed ones",
            ),
        ];
        let mut shown: Vec<AnyElement> = Vec::new();
        for (state, count, words, shows) in parts {
            if count == 0 {
                continue;
            }
            if !shown.is_empty() {
                let dot = div().text_color(palette.ghost()).child(label("·"));
                shown.push(dot.into_any_element());
            }
            let is_on = self.shows.glance().filter == Some(state);
            let part = self.filters(state, &words, shows, cx);
            let part = part.child(label(words).cut());
            let part = part.hover(|style| style.text_color(palette.high()));
            let part = part.when(is_on, |part| part.text_color(palette.high()));
            shown.push(part.into_any_element());
        }
        line.children(shown)
    }

    // ── What to know now, on the right ──

    fn gauge(
        &self,
        fact: &Fact,
        letters: impl Iterator<Item = (char, bool)>,
        palette: Palette,
    ) -> Div {
        let color = if fact.is_urgent {
            palette.med()
        } else {
            palette.dim()
        };
        let value = letters.enumerate().map(|(nth, (letter, rolls))| {
            let letter_of = div().child(label(letter.to_string()).spacing(-0.015).tabular());
            if !rolls {
                return letter_of.into_any_element();
            }
            let rolling = Animation::new(DIGIT_ROLLS).with_easing(curve(SETTLES));
            let from = 0.7 * FACT_TEXT * FACT_LINE;
            let name = SharedString::from(format!("digit {nth} {}", self.shows.rolls()));
            letter_of
                .relative()
                .with_animation(name, rolling, move |letter, come| {
                    letter.top(px(from * (1.0 - come))).opacity(come)
                })
                .into_any_element()
        });
        let words = div()
            .flex()
            .flex_col()
            .items_end()
            .min_w_0()
            .text_size(px(FACT_TEXT))
            .line_height(relative(FACT_LINE))
            .text_color(color)
            .child(
                div()
                    .flex()
                    .overflow_hidden()
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(value),
            )
            .child(
                div()
                    .flex()
                    .max_w(px(FACT_MOST))
                    .min_w_0()
                    .child(label(fact.label.clone()).cut()),
            );
        div()
            .flex()
            .items_center()
            .max_w_full()
            .gap(px(10.0))
            .child(words)
    }

    fn slot(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let hover = Hover::of("slot", window, cx);
        let is_on = hover.is_on(cx);
        let to = if is_on { 1.0 } else { 0.0 };
        let shown = transition("quick", to, over(SWAPS, easing::EASE), window, cx);
        let moves = !cx.reduce_motion();

        let fact = self.shows.fact().map(|fact| {
            let mark = fact_mark(fact.mark, palette, window, cx);
            let letters = self.shows.letters();
            let letters = letters.map(|(letter, rolls)| (letter, rolls && moves));
            let gauge = self.gauge(fact, letters, palette).child(mark);
            let comes = Animation::new(FACT_COMES).with_easing(curve(CROSSFADE));
            let name = SharedString::from(format!("comes {}", fact.key));
            if moves {
                gauge
                    .with_animation(name, comes, |gauge, come| gauge.opacity(come))
                    .into_any_element()
            } else {
                gauge.into_any_element()
            }
        });
        let outgoing = self.shows.outgoing().filter(|_| moves).map(|fact| {
            let mark = window.with_id("outgoing", |window| {
                fact_mark(fact.mark, palette, window, cx)
            });
            let letters = fact.value.chars().map(|letter| (letter, false));
            let goes = Animation::new(FACT_GOES).with_easing(curve(CROSSFADE));
            let name = SharedString::from(format!("goes {}", fact.key));
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_end()
                .child(self.gauge(fact, letters, palette).child(mark))
                .with_animation(name, goes, |gauge, gone| gauge.opacity(1.0 - gone))
        });
        let facts = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_end()
            .opacity(1.0 - shown)
            .children(outgoing)
            .children(fact);
        let quick = (is_on || shown > 0.0).then(|| self.quick(palette, window, cx).opacity(shown));
        let (least, most) = SLOT;
        let island = cx.weak_entity();
        let listens = hover.listen();
        reached(div().id("slot"))
            .relative()
            .flex_none()
            .h_full()
            .min_w(px(least))
            .max_w(relative(most))
            .on_hover(move |is_on, window, cx| {
                listens(is_on, window, cx);
                if !*is_on {
                    let _ = island.update(cx, |island, cx| {
                        if island.shows.disarm() {
                            cx.notify();
                        }
                    });
                }
            })
            .child(facts)
            .children(quick)
    }

    /// What can be done at once, while the pointer is on the facts.
    fn quick(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let fades = |rest: Hsla, hovered: Hsla| Fades {
            rest,
            hovered,
            background: filled(palette),
            duration: HOVERS,
        };
        let plain = fades(palette.dim(), palette.high());
        let shaped = |button: Stateful<Div>| {
            button
                .min_w(px(28.0))
                .h(px(28.0))
                .px(px(7.0))
                .gap(px(6.0))
                .rounded(px(7.0))
        };
        let new = fading("new agent", "New agent", &plain, window, cx)
            .child(icon(Icon::Plus, 14.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.prevent_default();
                let state = this.scene.read(cx).state.clone();
                state.update(cx, |state, cx| state.new_session(cx));
            }));
        let stop = self.shows.stop().map(|(says, asks)| {
            let looks = if asks.is_some() {
                fades(colored(ARMED), colored(ARMED))
            } else {
                fades(palette.dim(), palette.high())
            };
            fading("stop all", says, &looks, window, cx)
                .child(filled_square())
                .when_some(asks, |stop, asks| {
                    stop.bg(colored(BADGE.0).opacity(0.18)).child(label(asks))
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    if this.shows.press_stop() {
                        this.scene.update(cx, Scene::stop_all);
                    }
                    cx.notify();
                }))
        });
        let activity = fading("activity", "Activity", &plain, window, cx)
            .child(icon(Icon::Activity, 14.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.prevent_default();
                this.scene.update(cx, Scene::toggle_feed);
            }));
        let says = format!("Search and commands ({FIND})");
        let search = fading("search", says, &plain, window, cx)
            .child(icon(Icon::Search, 14.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.prevent_default();
                this.scene.update(cx, |scene, cx| scene.search(cx));
            }));
        let buttons = [Some(new), stop, Some(activity), Some(search)];
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-4.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .text_size(px(12.5))
            .children(buttons.into_iter().flatten().map(shaped))
    }

    // ── Its line ──

    fn fleet(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let whole = self.shows.glance().counts.whole();
        let words = div()
            .id("words")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .line_height(relative(1.2))
            .child(self.headline(palette, cx))
            .child(self.under(palette, cx));
        let rings = self.rings(palette, window, cx).id("rings");
        div()
            .gap(px(11.0))
            .pl(px(RINGS_AT.0))
            .pr(px(14.0))
            .child(titled(rings, whole.clone()))
            .child(titled(words, whole))
            .child(self.slot(palette, window, cx))
    }

    fn passing(&self, note: &Note, palette: Palette) -> Div {
        let sign = if note.is_trouble {
            div()
                .text_color(hsla(palette.theme.color.error.text))
                .child(icon(Icon::TriangleAlert, 13.0))
        } else {
            div().child(mark(13.0, palette.high()))
        };
        div()
            .gap(px(9.0))
            .px(px(13.0))
            .text_size(px(12.5))
            .child(sign.flex_none())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(note.text.clone()).cut()),
            )
    }

    fn recenter(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let button = small_button("re-center", "Re-center", palette)
            .w(px(24.0))
            .mr(px(4.0))
            .child(icon(Icon::Crosshair, 13.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.prevent_default();
                cx.emit(Wants::Quiet);
                this.scene
                    .update(cx, |scene, cx| scene.recenter(window, cx));
            }));
        titled(
            reached(button),
            "Re-center: you are steering the camera; let it follow again",
        )
    }
}

/// A button that the pointer reaches before the island opens under it.
fn reached(button: Stateful<Div>) -> Stateful<Div> {
    button.on_mouse_move(|_, window, _| window.prevent_default())
}

/// Lucide's square, filled, in the colour of the text around it.
fn filled_square() -> impl IntoElement {
    const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#000" stroke="#000" stroke-width="2"><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"##;
    let draw = |bounds, (), window: &mut Window, cx: &mut gpui::App| {
        let unturned = TransformationMatrix::unit();
        paint_svg(
            bounds,
            "filled square".into(),
            Some(SQUARE),
            unturned,
            window,
            cx,
        );
    };
    canvas(|_, _, _| (), draw).flex_none().size(px(11.0))
}

/// Fleetify's mark in the rings, while agents work. It moves all the time, so
/// it is a view of its own over the island.
pub struct Breath;

impl Render for Breath {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mark = fleetify(palette(window, cx).high());
        let whole = div().size(px(RINGS)).child(mark);
        if cx.reduce_motion() {
            return whole.into_any_element();
        }
        let breath = Animation::new(Duration::from_millis(3400))
            .repeat()
            .with_max_fps(30.0);
        let along = curve(easing::EASE_IN_OUT);
        whole
            .with_animation("breath", breath, move |mark, time| {
                let there = 1.0 - (2.0 * time - 1.0).abs();
                mark.opacity(1.0 - 0.4 * along(there))
            })
            .into_any_element()
    }
}

impl Render for Island {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let row = match self.shows.note() {
            Some(note) => self.passing(note, palette),
            None => self.fleet(palette, window, cx),
        };
        let is_steered = self.shows.glance().is_steered;
        let recenter = is_steered.then(|| self.recenter(palette, cx));
        let row = row.flex_1().min_w_0().h_full().flex().items_center();
        let comes = Animation::new(ROW_COMES).with_easing(curve(easing::EASE_OUT));
        let row = if cx.reduce_motion() {
            row.into_any_element()
        } else {
            row.with_animation(("row", self.shows.rows()), comes, |row, come| {
                row.opacity(come)
            })
            .into_any_element()
        };
        div()
            .id("island")
            .size_full()
            .flex()
            .items_center()
            .text_color(palette.high())
            .on_click(cx.listener(|_, _, window, cx| {
                // One of its buttons took it.
                if !window.default_prevented() {
                    cx.emit(Wants::Open);
                }
            }))
            .child(row)
            .children(recenter)
    }
}
