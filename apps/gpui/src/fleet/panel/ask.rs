//! Questions to Fleet about the sessions, which it only answers
//! (`AskFleetCard`).

use gpui::{
    div, prelude::*, px, relative, Context, Entity, FontWeight, SharedString, Task, WeakEntity,
    Window,
};
use gpui_base::input::{Escape, InputEvent, InputState};

use super::parts::Kit;
use super::FleetPanel;
use crate::assets::Icon;
use crate::fleet::{colored, BLUE};
use crate::settings::parts::{filled, line};
use crate::state::AppState;
use crate::ui::button::{pressable, ringed};
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph, written};

/// How many answers are kept.
const KEPT: usize = 6;
const HINT: &str = "What's ct stuck on? Who's idle?";
const FAILED: &str = "Couldn't reach Fleet — try again.";
pub const CATCH_UP: &str =
    "Catch me up on what each session has been doing and where I should focus.";

struct Answered {
    question: SharedString,
    answer: SharedString,
}

pub struct AskFleet {
    state: Entity<AppState>,
    panel: WeakEntity<FleetPanel>,
    question: Entity<InputState>,
    is_open: bool,
    /// Newest first.
    answers: Vec<Answered>,
    asking: Option<Task<()>>,
    room: f32,
}

impl AskFleet {
    pub fn new(
        state: Entity<AppState>,
        panel: WeakEntity<FleetPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let question = field(HINT, window, cx);
        cx.subscribe_in(
            &question,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.ask(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        )
        .detach();
        Self {
            state,
            panel,
            question,
            is_open: false,
            answers: Vec::new(),
            asking: None,
            room: 0.0,
        }
    }

    pub fn set_room(&mut self, room: f32) {
        self.room = room;
    }

    /// Opens with this question written, to be sent.
    pub fn write(&mut self, question: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = true;
        self.question
            .update(cx, |field, cx| field.set_value(question, window, cx));
        cx.notify();
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.question.read(cx).value();
        let question = SharedString::from(written.trim().to_owned());
        if question.is_empty() || self.asking.is_some() {
            return;
        }
        self.question
            .update(cx, |field, cx| field.set_disabled(true, cx));
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let panel = self.panel.clone();
        self.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let asks = client.clone();
            let sees = runtime.spawn(async move {
                let both = tokio::join!(asks.shows_elsewhere(), asks.fleet_sees_elsewhere());
                matches!(both, (Ok(true), Ok(true)))
            });
            // It isn't told of what it may not know of for sure.
            let sees = sees.await.unwrap_or(false);
            let Ok(snapshot) = panel.read_with(cx, |panel, cx| panel.snapshot(sees, cx)) else {
                return;
            };
            let asked = question.to_string();
            let answer = runtime.spawn(async move { client.ask_fleet(&asked, &snapshot).await });
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = None;
                let (answer, is_told) = match answer {
                    Ok(Ok(answer)) => (answer.into(), true),
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "couldn't ask Fleet");
                        (FAILED.into(), false)
                    }
                    Err(error) => {
                        tracing::error!(%error, "a question to Fleet ended");
                        (FAILED.into(), false)
                    }
                };
                this.question.update(cx, |field, cx| {
                    field.set_disabled(false, cx);
                    // Another one may have been written into it meanwhile.
                    if is_told && question == field.value().trim() {
                        field.set_value("", window, cx);
                    }
                });
                this.answers.insert(0, Answered { question, answer });
                this.answers.truncate(KEPT);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn body(&self, kit: &Kit, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = kit.palette;
        let is_asking = self.asking.is_some();
        let can_ask = !is_asking && !self.question.read(cx).value().trim().is_empty();
        let color = if can_ask {
            palette.high()
        } else {
            palette.ghost()
        };
        let press = ringed(pressable("ask", "Ask"), "ask", 5.0, window, cx)
            .flex_none()
            .gap(px(4.0))
            .px(px(10.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .when(can_ask, |press| press.bg(filled(palette)))
            .when(!can_ask, |press| press.cursor_default())
            .map(|press| {
                if is_asking {
                    press.child(loader(11.0, color))
                } else {
                    press
                        .child(icon(Icon::Send, 10.0).stroke(2.2))
                        .child(label("Ask"))
                }
            })
            .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx)));
        // What is asked stays as it is, though it can't be changed then.
        let hint = if is_asking {
            palette.high()
        } else {
            palette.high().opacity(0.5)
        };
        let input = div()
            .flex_1()
            .min_w_0()
            .pt(px(7.0))
            .pb(px(5.0))
            .px(px(10.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(12.0))
            // It is not for the page beside the panel.
            .capture_action(|_: &Escape, _, cx| cx.stop_propagation())
            .child(hinted(&self.question, hint, palette, cx));
        // The part's sides, and Fleet's sign with its gap.
        let room = kit.room - 28.0;
        let answers = self.answers.iter().map(|one| {
            let sign = div()
                .flex_none()
                .mt(px(2.0))
                .text_color(colored(BLUE))
                .child(icon(Icon::Brain, 10.0).stroke(2.2));
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(relative(1.4))
                        .text_color(palette.med())
                        .child(paragraph(one.question.clone()).within(px(room))),
                )
                .child(
                    div().flex().items_start().gap(px(7.0)).child(sign).child(
                        div()
                            .min_w_0()
                            .text_size(px(11.5))
                            .line_height(relative(1.45))
                            .text_color(palette.low())
                            .child(written(&one.answer).within(px(room - 17.0))),
                    ),
                )
        });
        let answers = (!self.answers.is_empty())
            .then(|| div().flex().flex_col().gap(px(7.0)).children(answers));
        div()
            .mt(px(9.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(
                div()
                    .flex()
                    .items_stretch()
                    .gap(px(6.0))
                    .child(input)
                    .child(press),
            )
            .children(answers)
    }
}

impl Render for AskFleet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::palette(window, cx);
        let kit = Kit::new(palette, self.room, cx);
        let count = self.answers.len();
        let head = kit
            .fold("Ask Fleet", Icon::Brain, count, self.is_open, window, cx)
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_open = !this.is_open;
                cx.notify();
            }));
        let body = self.is_open.then(|| self.body(&kit, window, cx));
        kit.part().child(head).children(body)
    }
}
