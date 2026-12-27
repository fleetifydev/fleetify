//! What an agent asks, on its card: every question at once
//! (`chat/ask-question-card.tsx`).

use std::time::Duration;

use fleetify_client::protocol::{Question, QuestionOption};
use fleetify_viewmodel::chat::asking::Form;
use gpui::{
    div, prelude::*, AnyElement, App, Context, Div, Entity, Focusable as _, FontWeight,
    MouseButton, Pixels, SharedString, Stateful, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::body::{press, Ink};
use super::cards::Cards;
use crate::theme::hsla;
use crate::ui::button::faded;
use crate::ui::field::{field, hinted};
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

const FADES: Duration = Duration::from_millis(120);
/// What a browser gives a hint without a colour of its own.
const HINT: u32 = 0x0075_7575;

/// The fields for the user's own answers.
#[derive(Default)]
pub struct Fields {
    /// The questions they are for.
    of: String,
    /// One for each question that takes an answer of the user's own.
    fields: Vec<Option<Entity<InputState>>>,
}

impl Fields {
    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let mut fields = self.fields.iter().flatten();
        fields.any(|field| field.focus_handle(cx).is_focused(window))
    }
}

fn takes_own(question: &Question) -> bool {
    question.allow_other || question.options.is_empty()
}

impl Cards {
    pub(super) fn questions(
        &mut self,
        id: &str,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(form) = self.scene.read(cx).form(id).cloned() else {
            return div().into_any_element();
        };
        self.keep_fields(id, &form, window, cx);
        let palette = ink.palette;
        let room = width - 2.0 * (ink.px(13.0) + ink.hairline());
        let mut asked = div();
        for nth in 0..form.questions().len() {
            asked = asked.child(self.question(id, &form, nth, room, ink, window, cx));
        }
        let title = ink
            .text(10.0, 15.0, palette.dim())
            .mb(ink.px(9.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label("QUESTION").spacing(0.03));
        div()
            .mb(ink.px(6.0))
            .rounded(ink.px(8.0))
            .border(ink.hairline())
            .border_color(ink.subtle_line())
            .bg(hsla(palette.theme.color.surface.sidebar))
            .py(ink.px(11.0))
            .px(ink.px(13.0))
            // The map isn't dragged by it.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(title)
            .child(asked)
            .child(self.answers(id, form.answers().is_some(), ink))
            .into_any_element()
    }

    /// Makes the fields for `form`, and has them hold what it does.
    fn keep_fields(&mut self, id: &str, form: &Form, window: &mut Window, cx: &mut Context<Self>) {
        let look = self.looks.entry(id.to_owned()).or_default();
        if look.fields.of != form.id() {
            let questions = form.questions().iter().enumerate();
            let fields = questions.map(|(nth, question)| {
                takes_own(question).then(|| own_field(id, nth, question, window, cx))
            });
            look.fields = Fields {
                of: form.id().to_owned(),
                fields: fields.collect(),
            };
        }
        for (nth, field) in look.fields.fields.iter().enumerate() {
            let Some(field) = field else { continue };
            // A choice takes the place of the user's own words.
            let own = form.own(nth);
            if field.read(cx).text() != own {
                let own = own.to_owned();
                field.update(cx, |field, cx| field.set_value(own, window, cx));
            }
        }
    }

    #[expect(clippy::too_many_arguments, reason = "all of it is about one question")]
    fn question(
        &mut self,
        id: &str,
        form: &Form,
        nth: usize,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = ink.palette;
        let question = &form.questions()[nth];
        let name = SharedString::from(format!("question {nth}"));
        let options = window.with_id(name.clone(), |window| {
            let mut options = Vec::with_capacity(question.options.len());
            for option in &question.options {
                let of = Choice {
                    question: nth,
                    is_multiple: question.multi_select,
                    is_on: form.is_picked(nth, &option.label),
                    width,
                };
                options.push(self.option(id, option, &of, ink, window, cx));
            }
            options
        });
        let answers = div().flex().flex_col().gap(ink.px(5.0)).children(options);
        let look = self.looks.get(id);
        let own = look.and_then(|look| look.fields.fields.get(nth)?.clone());
        let own = own.map(|own| {
            let has_words = !form.own(nth).trim().is_empty();
            let color = if has_words {
                hsla(palette.theme.color.border.strong)
            } else {
                ink.subtle_line()
            };
            div()
                .h(ink.px(36.8))
                .px(ink.px(11.0))
                .flex()
                .items_center()
                .rounded(ink.px(6.0))
                .border(ink.hairline())
                .border_color(color)
                .when(has_words, |own| own.bg(palette.fg(0.07)))
                .text_size(ink.px(12.5))
                .line_height(ink.px(18.75))
                .text_color(palette.high())
                .child(div().flex_1().min_w_0().child(hinted(
                    &own,
                    gpui::rgb(HINT).into(),
                    palette,
                    cx,
                )))
        });
        div()
            .id(name)
            .mb(ink.px(12.0))
            .child(
                ink.text(13.5, 19.575, palette.high())
                    .mb(ink.px(8.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(paragraph(question.question.clone()).within(width)),
            )
            .child(answers.children(own))
    }

    fn option(
        &self,
        id: &str,
        option: &QuestionOption,
        of: &Choice,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = ink.palette;
        let name = SharedString::from(option.label.clone());
        let (line, wash, hover) = window.with_id(name.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let (line, wash) = match of.is_on {
                true => (hsla(palette.theme.color.border.strong), 0.07),
                false if hover.is_on(cx) => (ink.subtle_line(), 0.04),
                false => (ink.subtle_line(), 0.0),
            };
            let line = faded("line", line, FADES, window, cx);
            let wash = faded("wash", palette.fg(wash), FADES, window, cx);
            (line, wash, hover)
        });
        let high = palette.high();
        let (edge, color) = if of.is_on {
            (high, high)
        } else {
            (palette.fg(0.3), palette.med())
        };
        let (radius, dot, dot_radius) = if of.is_multiple {
            (4.0, 6.0, 1.5)
        } else {
            (7.0, 5.0, 2.5)
        };
        let page = hsla(palette.theme.color.surface.page);
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .mt(ink.px(1.0))
            .size(ink.px(14.0))
            .rounded(ink.px(radius))
            .border(ink.hairline())
            .border_color(edge)
            .when(of.is_on, |mark| {
                mark.bg(high)
                    .child(div().size(ink.px(dot)).rounded(ink.px(dot_radius)).bg(page))
            });
        let room = of.width - 2.0 * (ink.px(11.0) + ink.hairline()) - ink.px(14.0 + 9.0);
        let about = option.description.clone().filter(|about| !about.is_empty());
        let words = div()
            .flex()
            .flex_col()
            .gap(ink.px(2.0))
            .child(
                ink.text(12.5, 16.875, color)
                    .font_weight(FontWeight::MEDIUM)
                    .child(paragraph(option.label.clone()).within(room)),
            )
            .children(about.map(|about| {
                ink.text(11.5, 16.1, palette.dim())
                    .child(paragraph(about).within(room))
            }));
        let (id, question, picked) = (id.to_owned(), of.question, option.label.clone());
        press(name)
            .items_start()
            .w_full()
            .py(ink.px(8.0))
            .px(ink.px(11.0))
            .gap(ink.px(9.0))
            .rounded(ink.px(6.0))
            .border(ink.hairline())
            .border_color(line)
            .bg(wash)
            .on_hover(hover.listen())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.scene.update(cx, |scene, cx| {
                    if let Some(form) = scene.form_mut(&id) {
                        form.pick(question, &picked);
                        cx.notify();
                    }
                });
            }))
            .child(mark)
            .child(words)
    }

    fn answers(&self, id: &str, is_complete: bool, ink: &Ink) -> Div {
        let palette = ink.palette;
        let (scene, of) = (self.scene.clone(), id.to_owned());
        let skip = press("skip")
            .h(ink.px(26.0))
            .px(ink.px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .on_click(move |event, _, cx| {
                // The second of a double click would be on the next question.
                if event.click_count() == 1 {
                    scene.read(cx).answer(&of, None);
                }
            })
            .child(label("Skip"));
        let (scene, of) = (self.scene.clone(), id.to_owned());
        let submit = press("submit")
            .h(ink.px(26.0))
            .px(ink.px(12.0))
            .rounded(ink.px(6.0))
            .border(ink.hairline())
            .border_color(palette.fg(0.12))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label("Submit"));
        let submit = if is_complete {
            submit
                .bg(palette.high())
                .text_color(hsla(palette.theme.color.surface.page))
                .on_click(move |_, _, cx| scene.read(cx).submit(&of))
        } else {
            submit
                .bg(palette.fg(0.07))
                .text_color(palette.low())
                .cursor_default()
        };
        ink.text(12.0, 18.0, palette.dim())
            .flex()
            .justify_end()
            .gap(ink.px(6.0))
            .mt(ink.px(4.0))
            .child(skip)
            .child(submit)
    }
}

/// Where an option is, and whether it is picked.
struct Choice {
    question: usize,
    is_multiple: bool,
    is_on: bool,
    width: Pixels,
}

fn own_field(
    id: &str,
    nth: usize,
    question: &Question,
    window: &mut Window,
    cx: &mut Context<Cards>,
) -> Entity<InputState> {
    let hint = question.placeholder.clone().unwrap_or_else(|| {
        let hint = if question.options.is_empty() {
            "Write your answer…"
        } else {
            "Or write your own answer…"
        };
        hint.to_owned()
    });
    let own = field(hint, window, cx);
    let id = id.to_owned();
    cx.subscribe(&own, move |this, field, event: &InputEvent, cx| {
        match event {
            InputEvent::Change => {
                let words = field.read(cx).text().to_string();
                this.scene.update(cx, |scene, cx| {
                    if let Some(form) = scene.form_mut(&id) {
                        form.write(nth, &words);
                        cx.notify();
                    }
                });
            }
            InputEvent::PressEnter { .. } => this.scene.read(cx).submit(&id),
            // The camera leaves the user alone while they write.
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
        }
    })
    .detach();
    own
}
