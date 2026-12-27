//! The island at the top of the map: how the fleet stands, and in turn what
//! the user should know now (`fleet/fleet-island.tsx`, while it is closed). Its
//! frame is the dock's.
//!
//! The map calls for a new look at it with every frame it moves by. It is drawn
//! anew only when what it shows is another.

use std::collections::VecDeque;
use std::time::Duration;

use chrono::{Local, TimeZone};
use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::fleet::camera::Base;
use fleetify_viewmodel::fleet::island::{facts, Agent, Counts, Fact, WindowWatch};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::map::CameraMode;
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

/// How long a note stands in it, and a fact: one that needs care stays longer.
const NOTE_STAYS: Duration = Duration::from_millis(3600);
const FACT_STAYS: Duration = Duration::from_secs(9);
const URGENT_STAYS: Duration = Duration::from_secs(12);
/// How long a fact that goes is still drawn.
const LEAVES: Duration = Duration::from_millis(460);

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

/// What passes through the island for a moment.
struct Note {
    text: SharedString,
    is_trouble: bool,
}

/// What it shows of the fleet.
#[derive(Default, PartialEq)]
struct Glance {
    counts: Counts,
    facts: Vec<Fact>,
    unread: usize,
    filter: Option<NodeState>,
    /// The user holds the camera, so it doesn't follow the work.
    is_steered: bool,
}

pub struct Island {
    scene: Entity<Scene>,
    glance: Glance,
    windows: WindowWatch,
    note: Option<Note>,
    /// The notes that wait for their turn.
    notes: VecDeque<Note>,
    noting: Task<()>,
    turn: usize,
    /// The turn that `turning` ends, and how long it lasts.
    timed: Option<(usize, Duration)>,
    turning: Task<()>,
    fact: Option<Fact>,
    /// The fact before it, while that goes.
    outgoing: Option<Fact>,
    leaving: Task<()>,
    /// What the value was before it changed, and how often one did.
    rolled: Option<String>,
    rolls: usize,
    /// How many rows were shown, each of which fades in.
    rows: usize,
    /// The next press stops every agent.
    is_armed: bool,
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
            let note = Note {
                text: what.clone(),
                is_trouble: false,
            };
            this.pass_on(note, cx);
        })
        .detach();
        let mut island = Self {
            scene,
            glance: Glance::default(),
            windows: WindowWatch::default(),
            note: None,
            notes: VecDeque::new(),
            noting: Task::ready(()),
            turn: 0,
            timed: None,
            turning: Task::ready(()),
            fact: None,
            outgoing: None,
            leaving: Task::ready(()),
            rolled: None,
            rolls: 0,
            rows: 0,
            is_armed: false,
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
        self.rows += 1;
        self.is_armed = false;
        cx.notify();
    }

    /// Whether Fleetify's mark breathes in the rings: that is drawn over the
    /// island, which it would have drawn anew all the time.
    pub fn breathes(&self) -> bool {
        self.note.is_none() && self.glance.counts.working > 0
    }

    // ── What it shows ──

    fn look(&mut self, cx: &mut Context<Self>) {
        let now = unix_now();
        let scene = self.scene.read(cx);
        let usage = scene.state.read(cx).usage();
        let sessions = scene.stage.sessions().iter().map(|session| &**session);
        let plans = usage.plans(sessions, now);
        let agents: Vec<_> = scene
            .stage
            .map
            .sessions()
            .iter()
            .filter_map(|of| {
                let session = scene.stage.session(&of.id)?;
                let chat = scene.chats.get(&of.id);
                let shown = chat.map(|chat| &chat.shown.snapshot);
                Some(Agent {
                    title: &session.title,
                    state: of.state,
                    at: chat
                        .and_then(|chat| chat.trail.last_at)
                        .or(Some(of.created_at)),
                    asked_at: chat.and_then(|chat| chat.trail.asked_at),
                    live: shown.and_then(|shown| shown.live.as_ref()),
                    context: shown.and_then(|shown| shown.context),
                })
            })
            .collect();
        let is_still = scene.stage.map.camera_mode() == CameraMode::Still;
        let glance = Glance {
            counts: Counts::of(agents.iter().map(|agent| agent.state)),
            facts: facts(&agents, &plans, now, &on_the_clock),
            unread: scene.unread(),
            filter: scene.stage.filter,
            is_steered: scene.stage.map.camera_base() == Base::User && !is_still,
        };
        for news in self.windows.look(&plans, now, &on_the_clock) {
            let note = Note {
                text: news.text.into(),
                is_trouble: news.is_limit,
            };
            self.pass_on(note, cx);
        }
        if self.glance == glance {
            return;
        }
        if self.glance.is_steered != glance.is_steered {
            self.rows += 1;
        }
        self.is_armed &= glance.counts.working > 0;
        self.glance = glance;
        self.show_fact(cx);
        cx.notify();
    }

    /// Shows a note, after those that came before it.
    fn pass_on(&mut self, note: Note, cx: &mut Context<Self>) {
        self.notes.push_back(note);
        if self.note.is_none() {
            self.next_note(cx);
        }
    }

    fn next_note(&mut self, cx: &mut Context<Self>) {
        self.note = self.notes.pop_front();
        self.rows += 1;
        cx.notify();
        if self.note.is_some() {
            // The button that asks for the second press goes, and with it what
            // would say that the pointer left it.
            self.is_armed = false;
            self.noting = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(NOTE_STAYS).await;
                let _ = this.update(cx, Self::next_note);
            });
        }
    }

    /// Takes the fact whose turn it is, and lets the next one follow it.
    fn show_fact(&mut self, cx: &mut Context<Self>) {
        let facts = &self.glance.facts;
        let next = facts.get(self.turn % facts.len().max(1)).cloned();
        let stays = match &next {
            Some(fact) if fact.is_urgent => URGENT_STAYS,
            _ => FACT_STAYS,
        };
        if self.timed != Some((self.turn, stays)) {
            self.timed = Some((self.turn, stays));
            self.turning = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(stays).await;
                let _ = this.update(cx, |this, cx| {
                    this.turn += 1;
                    this.show_fact(cx);
                });
            });
        }
        if self.fact == next {
            return;
        }
        let was = std::mem::replace(&mut self.fact, next);
        cx.notify();
        let (Some(was), Some(is)) = (was, &self.fact) else {
            self.rolled = None;
            return;
        };
        if was.key == is.key {
            if was.value != is.value {
                self.rolled = Some(was.value);
                self.rolls += 1;
            }
            return;
        }
        self.rolled = None;
        self.outgoing = Some(was);
        self.leaving = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVES).await;
            let _ = this.update(cx, |this, cx| {
                this.outgoing = None;
                cx.notify();
            });
        });
    }

    // ── The fleet, on the left ──

    fn rings(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let unread = self.glance.unread;
        let badge = (unread > 0).then(|| {
            let count = match unread {
                10.. => "9+".to_owned(),
                _ => unread.to_string(),
            };
            let says = format!("{unread} new since you last looked · show the activity");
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
        let rings = Rings::of(self.glance.counts, window, cx);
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
        let is_on = self.glance.filter == Some(state);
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
        let counts = self.glance.counts;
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
        let counts = self.glance.counts;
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
            let is_on = self.glance.filter == Some(state);
            let part = self.filters(state, &words, shows, cx);
            let part = part.child(label(words).cut());
            let part = part.hover(|style| style.text_color(palette.high()));
            let part = part.when(is_on, |part| part.text_color(palette.high()));
            shown.push(part.into_any_element());
        }
        line.children(shown)
    }

    // ── What to know now, on the right ──

    fn gauge(&self, fact: &Fact, rolls: bool, palette: Palette) -> Div {
        let color = if fact.is_urgent {
            palette.med()
        } else {
            palette.dim()
        };
        let before = self.rolled.as_deref().filter(|_| rolls);
        let mut before = before.map(str::chars);
        let value = fact.value.chars().enumerate().map(|(nth, letter)| {
            let is_new = before
                .as_mut()
                .is_some_and(|before| before.next() != Some(letter));
            let letter_of = div().child(label(letter.to_string()).spacing(-0.015).tabular());
            if !is_new || !letter.is_ascii_digit() {
                return letter_of.into_any_element();
            }
            let rolling = Animation::new(DIGIT_ROLLS).with_easing(curve(SETTLES));
            let from = 0.7 * FACT_TEXT * FACT_LINE;
            let name = SharedString::from(format!("digit {nth} {}", self.rolls));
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

        let fact = self.fact.as_ref().map(|fact| {
            let mark = fact_mark(fact.mark, palette, window, cx);
            let gauge = self.gauge(fact, moves, palette).child(mark);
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
        let outgoing = self.outgoing.as_ref().filter(|_| moves).map(|fact| {
            let mark = window.with_id("outgoing", |window| {
                fact_mark(fact.mark, palette, window, cx)
            });
            let goes = Animation::new(FACT_GOES).with_easing(curve(CROSSFADE));
            let name = SharedString::from(format!("goes {}", fact.key));
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_end()
                .child(self.gauge(fact, false, palette).child(mark))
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
                    let _ = island.update(cx, |island, _| island.is_armed = false);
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
        let working = self.glance.counts.working;
        let stop = (working > 0).then(|| {
            let (says, looks) = if self.is_armed {
                let s = if working == 1 { "" } else { "s" };
                let says = format!("Press again to stop {working} running agent{s}");
                (says, fades(colored(ARMED), colored(ARMED)))
            } else {
                let says = format!("Stop every running agent ({working})");
                (says, fades(palette.dim(), palette.high()))
            };
            fading("stop all", says, &looks, window, cx)
                .child(filled_square())
                .when(self.is_armed, |stop| {
                    stop.bg(colored(BADGE.0).opacity(0.18))
                        .child(label(format!("Stop {working}?")))
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.is_armed = !this.is_armed;
                    if !this.is_armed {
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
        let whole = self.glance.counts.whole();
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

/// A time as the user's clock has it.
pub(super) fn on_the_clock(at: i64) -> String {
    let at = Local.timestamp_millis_opt(at).single();
    at.map_or_else(String::new, |at| at.format("%a %H:%M").to_string())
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
        let row = match &self.note {
            Some(note) => self.passing(note, palette),
            None => self.fleet(palette, window, cx),
        };
        let is_steered = self.glance.is_steered;
        let recenter = is_steered.then(|| self.recenter(palette, cx));
        let row = row.flex_1().min_w_0().h_full().flex().items_center();
        let comes = Animation::new(ROW_COMES).with_easing(curve(easing::EASE_OUT));
        let row = if cx.reduce_motion() {
            row.into_any_element()
        } else {
            row.with_animation(("row", self.rows), comes, |row, come| row.opacity(come))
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
