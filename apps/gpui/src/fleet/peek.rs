//! Fleet's voice on the composer: one line of what it said last, and the last
//! exchange in full over it (`FleetLine` in `fleet/fleet-cards.tsx`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_content::directives::strip_streaming;
use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::chat::working::Working;
use fleetify_viewmodel::chat::Block;
use fleetify_viewmodel::fleet::bar::{FleetLine, IDLE};
use fleetify_viewmodel::steps::Names;
use gpui::{
    deferred, div, linear_color_stop, linear_gradient, prelude::*, px, relative, Animation,
    AnimationExt as _, AnyElement, App, Context, Div, FontWeight, MouseButton, SharedString,
    Stateful, Task, Window,
};

use super::bar::Toolbar;
use crate::assets::{mono, system_ui};
use crate::chat::ink::{whole, Flow, Ink, Kept};
use crate::chat::markdown::markdown;
use crate::chat::message::written;
use crate::chat::working::working as working_line;
use crate::settings::parts::{filled, line};
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::motion::Hover;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, lettered, paragraph};
use crate::ui::tooltip::titled;
use crate::workspace::selecting::Selecting;

const TITLE: &str = "The last reply (click to keep it open)";
const FADES: Duration = Duration::from_millis(150);
/// How long the pointer stays before the last exchange opens, and is away
/// before it closes.
const OPENS_AFTER: Duration = Duration::from_millis(280);
const CLOSES_AFTER: Duration = Duration::from_millis(220);
const COMES: Duration = Duration::from_millis(220);
/// How a new line comes in.
const RISES: Duration = Duration::from_millis(500);
const BREATHES: Duration = Duration::from_millis(1600);
const BLINKS: Duration = Duration::from_millis(1000);
/// `zoom: .92`
const ZOOM: f32 = 0.92;
const WIDTH: f32 = 640.0;
/// Between the exchange and the line under it.
const OVER: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// For as long as the pointer is there.
    Hovered,
    Pinned,
}

/// The last exchange while it shows.
pub struct Peek {
    shows: Option<Shows>,
    turning: Option<Task<()>>,
    scroll: SmoothScroll,
    selecting: Selecting,
    kept: Rc<Kept>,
}

impl Peek {
    /// One that doesn't show.
    pub fn new(cx: &mut App) -> Self {
        Self {
            shows: None,
            turning: None,
            scroll: SmoothScroll::default(),
            selecting: Selecting::new(cx),
            kept: Rc::default(),
        }
    }

    pub fn shows(&self) -> bool {
        self.shows.is_some()
    }

    /// Forgets what is selected in it.
    pub fn unselect(&self) {
        self.selecting.texts.clear();
    }
}

impl Toolbar {
    /// Closes the last exchange. False when it isn't open.
    pub fn close_peek(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.peek.shows.is_some();
        if was_open {
            self.peek = Peek::new(cx);
            cx.notify();
        }
        was_open
    }

    fn hover_line(&mut self, on: bool, cx: &mut Context<Self>) {
        let after = if on { OPENS_AFTER } else { CLOSES_AFTER };
        self.peek.turning = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                if this.peek.shows != Some(Shows::Pinned) {
                    this.peek.shows = on.then_some(Shows::Hovered);
                    if !on {
                        this.peek.unselect();
                    }
                    cx.notify();
                }
            });
        }));
    }

    /// The line after Fleet's name.
    pub(super) fn line(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_word = !self.exchange.is_empty();
        let is_open = self.peek.shows.is_some();
        let hover = Hover::of("line-hover", window, cx);
        let is_lit = has_word && (is_open || hover.is_on(cx));
        let under = if is_lit {
            filled(palette)
        } else {
            hsla(palette.theme.color.surface.sidebar)
        };
        let color = match (has_word, is_lit) {
            (_, true) => palette.high(),
            (true, false) => palette.med(),
            (false, false) => palette.dim(),
        };
        let wash = filled(palette).opacity(if is_lit { 1.0 } else { 0.0 });
        let color = faded("line-color", color, FADES, window, cx);
        let wash = faded("line-wash", wash, FADES, window, cx);
        let still = cx.reduce_motion();
        let mut has_more = false;
        let says = match self.exchange.line() {
            FleetLine::Idle => cut(IDLE.into())
                .text_color(palette.ghost())
                .into_any_element(),
            FleetLine::Live(text) => {
                let caret = div()
                    .flex_none()
                    .w(px(5.0))
                    .h(px(11.0))
                    .ml(px(3.0))
                    .rounded(px(1.0))
                    .bg(palette.high());
                let caret = if still {
                    caret.into_any_element()
                } else {
                    let blinks = Animation::new(BLINKS).repeat().with_max_fps(4.0);
                    caret
                        .with_animation("blinks", blinks, |caret, time| {
                            caret.opacity(if time < 0.5 { 1.0 } else { 0.0 })
                        })
                        .into_any_element()
                };
                // Its newest words stay in view, and its start fades out.
                let fade = linear_gradient(
                    90.0,
                    linear_color_stop(under, 0.0),
                    linear_color_stop(under.opacity(0.0), 1.0),
                );
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_end()
                    .overflow_hidden()
                    .text_color(palette.high())
                    .child(div().flex_none().child(label(text)))
                    .child(caret)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(36.0))
                            .bg(fade),
                    )
                    .into_any_element()
            }
            FleetLine::Thinks(text) => {
                let line = cut(text.into()).text_color(palette.dim());
                breathing("thinks", line, still)
            }
            FleetLine::Said { id, text, more } => {
                has_more = more;
                let line = cut(text.into());
                if still {
                    line.into_any_element()
                } else {
                    let rises = Animation::new(RISES).with_easing(curve(RISE));
                    line.relative()
                        .with_animation(SharedString::from(id), rises, |line, time| {
                            line.opacity(time).top(px(5.0 * (1.0 - time)))
                        })
                        .into_any_element()
                }
            }
        };
        let more = has_more.then(|| {
            div()
                .flex_none()
                .px(px(6.0))
                .py(px(1.0))
                .rounded_full()
                .shadow(vec![palette.ring(line(palette), true)])
                .text_size(px(10.5))
                .line_height(px(15.75))
                .text_color(palette.ghost())
                .child(label("more"))
        });
        let row = |row: Stateful<Div>| {
            row.flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(color)
                .bg(wash)
        };
        let row = if has_word {
            let button = ringed(pressable("line", TITLE), "line-focus", 6.0, window, cx);
            let button = if is_open {
                button
            } else {
                titled(button, TITLE)
            };
            let listen = hover.listen();
            row(button)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_hover(cx.listener(move |this, on: &bool, window, cx| {
                    listen(on, window, cx);
                    this.hover_line(*on, cx);
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    let is_pinned = this.peek.shows == Some(Shows::Pinned);
                    this.peek.turning = None;
                    this.peek.shows = (!is_pinned).then_some(Shows::Pinned);
                    if is_pinned {
                        this.peek.unselect();
                    }
                    cx.notify();
                }))
        } else {
            row(div().id("line"))
        };
        let peek = (is_open && has_word).then(|| self.exchanged(palette, window, cx));
        div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .ml(px(6.0))
            .child(row.child(says).children(more))
            .children(peek)
            .into_any_element()
    }

    /// What there is of the answer so far, and what Fleet does now.
    fn under_way(&self, ink: &Ink, window: &mut Window, cx: &mut Context<Self>) -> Vec<Flow> {
        let now = self.transcript.read(cx).transcript().clone();
        let last = now.answer.iter().rev().find_map(|block| block.text());
        let last = last.map(strip_streaming).unwrap_or_default();
        let mut flows = written(&now, &last, ink, window, cx);
        let working = {
            let state = ink.state.read(cx);
            let server = |slug: &str| state.server_name(&ink.session, slug);
            let agent = |id: &str| state.session(id).map(|session| session.title.clone());
            let names = Names {
                server: &server,
                agent: &agent,
            };
            Working::of(&now, ink.reads, names)
        };
        flows.extend(working.map(|now| working_line(&now, ink, window, cx)));
        flows
    }

    /// What the user wrote last, and what Fleet answered.
    fn exchanged(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const BESIDE: f32 = 16.0;
        let page = window.viewport_size();
        let width = WIDTH.min(f32::from(page.width) * 0.7);
        let most = (f32::from(page.height) * 0.52).min(460.0);
        let room = width - 2.0 * BESIDE;
        let asked = self.exchange.asked.clone().map(|asked| {
            let own = div()
                .max_w(relative(0.8))
                .px(px(11.0))
                .py(px(6.0))
                .rounded(px(12.0))
                .rounded_br(px(4.0))
                .bg(filled(palette))
                .text_color(palette.high())
                .text_size(px(12.5))
                .line_height(relative(1.45))
                .child(paragraph(asked).in_room_of(room * 0.8 - 22.0));
            div().flex().justify_end().child(own)
        });
        let live = self.exchange.live.as_ref();
        let reply = self.exchange.reply.iter();
        let texts = reply
            .filter(|_| live.is_none() && !self.exchange.is_thinking)
            .flat_map(|reply| reply.content.iter())
            .filter_map(Block::text)
            .map(str::to_owned);
        let texts = texts.filter(|text| !text.trim().is_empty());
        let texts: Vec<SharedString> = texts.map(SharedString::from).collect();
        let state = self.scene.read(cx).state.clone();
        let session: Arc<str> = state.read(cx).fleet_id().into();
        let reply = if live.is_none() && self.exchange.is_thinking {
            let waits = div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.dim())
                .child(label("Thinking…"));
            breathing("waits", waits, cx.reduce_motion())
        } else {
            let (texts_of, kept) = (self.peek.selecting.texts.clone(), self.peek.kept.clone());
            let ink = Ink::new(palette, mono(cx), texts_of, kept, state, session, room);
            let ink = ink.zoomed(ZOOM);
            self.peek.selecting.texts.begin();
            let flows = if live.is_some() {
                self.under_way(&ink, window, cx)
            } else {
                let texts = texts.iter();
                texts.map(|text| markdown(text, &ink, window, cx)).collect()
            };
            let written = div().child(whole(flows, 0.0, ZOOM));
            let selecting: fn(&mut Self) -> &mut Selecting = |this| &mut this.peek.selecting;
            let written = self.peek.selecting.in_area(written, selecting, cx);
            written.into_any_element()
        };
        let body = self
            .peek
            .scroll
            .area("exchange", window, cx)
            .max_h(px(most))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(10.0))
                    .pt(px(14.0))
                    .px(px(BESIDE))
                    .pb(px(6.0))
                    .children(asked)
                    .child(reply),
            );
        let foot = pressable("whole", "The whole conversation")
            .w_full()
            .justify_end()
            .gap(px(6.0))
            .pt(px(8.0))
            .px(px(14.0))
            .pb(px(10.0))
            .border_t_1()
            .border_color(line(palette))
            .text_size(px(11.5))
            .line_height(px(17.25))
            .text_color(palette.dim())
            .hover(|style| style.text_color(palette.high()))
            .child(label("The whole conversation"))
            .child(
                div()
                    .font_family(system_ui(cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(10.0))
                    .child(label("↵")),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_peek(cx);
                this.scene
                    .update(cx, |scene, cx| scene.talk_to_fleet(window, cx));
            }));
        let shadow = cast(gpui::black().opacity(0.45), [0.0, 18.0], 48.0, -12.0);
        let shown = lettered(div(), palette)
            .flex()
            .flex_col()
            .w(px(width))
            .rounded(px(14.0))
            .bg(hsla(palette.theme.color.surface.page))
            .shadow(vec![shadow, palette.ring(line(palette), false)])
            .child(body)
            .child(foot);
        let coming = Animation::new(COMES).with_easing(curve(RISE));
        let whole = div()
            .id("peek")
            .absolute()
            .left(px(-6.0))
            .bottom_full()
            // The pointer can cross the gap.
            .pb(px(OVER))
            .occlude()
            .on_hover(cx.listener(|this, on: &bool, _, cx| this.hover_line(*on, cx)))
            .child(shown)
            .with_animation("comes", coming, |peek, time| {
                peek.opacity(time).pb(px(OVER - 6.0 * (1.0 - time)))
            });
        deferred(whole).with_priority(1)
    }
}

/// `cubic-bezier(.2,.8,.2,1)`
const RISE: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.8,
    x2: 0.2,
    y2: 1.0,
};

fn cut(text: SharedString) -> Div {
    let text = crate::ui::text::closed_up(&text);
    div().flex().min_w_0().child(label(text).cut())
}

/// Something that is under way (`fr-tt-breathe`).
fn breathing(id: &'static str, shown: Div, still: bool) -> AnyElement {
    if still {
        return shown.into_any_element();
    }
    let along = curve(easing::EASE_IN_OUT);
    let breathes = Animation::new(BREATHES).repeat().with_max_fps(20.0);
    shown
        .with_animation(id, breathes, move |shown, time| {
            let there = 1.0 - (2.0 * time - 1.0).abs();
            shown.opacity(1.0 - 0.65 * along(there))
        })
        .into_any_element()
}
