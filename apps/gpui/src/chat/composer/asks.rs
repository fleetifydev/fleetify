//! What the agent asks of the user, over the field: its questions, answered
//! one by one, and whether it may use a tool (`chat/permission-detail.tsx`).

use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{Answer, Question};
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::asking::{asked, Answering, Asked};
use fleetify_viewmodel::chat::PermissionRequest;
use fleetify_viewmodel::fleet::ask;
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, FocusHandle,
    Focusable as _, FontWeight, Keystroke, MouseButton, SharedString, Window,
};
use gpui_base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_base::motion::{transition, MotionReveal};

use super::{same_arc, Composer};
use crate::assets::{mono, Icon};
use crate::theme::{hsla, Palette};
use crate::ui::body::{BodyField, Look};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const OPENS: Duration = Duration::from_millis(240);
const QUICK: Duration = Duration::from_millis(120);
/// How many lines a field has for an answer of more than one.
const LINES: u8 = 4;

/// The colour that a browser gives a hint without one of its own.
const UNWRITTEN: u32 = 0x75_75_75;

/// The field for an answer in the user's own words.
pub(super) enum Own {
    Line(Entity<InputState>),
    Lines(Entity<BodyField>),
}

impl Own {
    fn new(
        question: &Question,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Composer>,
    ) -> Self {
        let hint = question.placeholder.clone().unwrap_or_else(|| {
            let hint = if question.options.is_empty() {
                "Write your answer…"
            } else {
                "Or write your own answer…"
            };
            hint.to_owned()
        });
        let prefill = question.prefill.as_deref().unwrap_or_default();
        let text = text.to_owned();
        if prefill.contains('\n') {
            const LINE: f32 = sizes::S12_5 * 1.5;
            let look = Look {
                frame: |palette, _| {
                    div()
                        .px(px(11.0))
                        .py(px(8.0))
                        .text_size(px(sizes::S12_5))
                        .line_height(px(LINE))
                        .text_color(palette.high())
                },
                hint: None,
                lines: LINES,
                line: LINE,
                least: LINE,
            };
            let field = cx.new(|cx| {
                let mut field =
                    BodyField::new(look, window, cx).hinted(|_| gpui::rgb(UNWRITTEN).into());
                field.ask(hint, cx);
                field.write(text, window, cx);
                field
            });
            let area = field.read(cx).area().clone();
            cx.subscribe_in(
                &area,
                window,
                |this, field, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let text = field.read(cx).text().to_string();
                        this.write_own(&text, cx);
                    }
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.go_on_with_own(window, cx),
                    _ => {}
                },
            )
            .detach();
            Self::Lines(field)
        } else {
            let field = crate::ui::field::field(hint, window, cx);
            field.update(cx, |field, cx| field.set_value(text, window, cx));
            cx.subscribe_in(
                &field,
                window,
                |this, field, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let text = field.read(cx).text().to_string();
                        this.write_own(&text, cx);
                    }
                    InputEvent::PressEnter { .. } => this.go_on_with_own(window, cx),
                    _ => {}
                },
            )
            .detach();
            Self::Line(field)
        }
    }

    fn focus(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Line(field) => field.focus_handle(cx),
            Self::Lines(field) => field.focus_handle(cx),
        }
    }

    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus(cx).is_focused(window)
    }

    fn empty(&self, window: &mut Window, cx: &mut Context<Composer>) {
        match self {
            Self::Line(field) => field.update(cx, |field, cx| field.set_value("", window, cx)),
            Self::Lines(field) => {
                field.update(cx, |field, cx| field.write(String::new(), window, cx));
            }
        }
    }

    fn show(&self, palette: Palette, cx: &mut Context<Composer>) -> AnyElement {
        match self {
            Self::Line(field) => {
                let style = InputEditorStyle {
                    foreground: palette.high(),
                    muted_foreground: gpui::rgb(UNWRITTEN).into(),
                    caret: palette.high(),
                    selection: palette.fg(0.2),
                    ..InputEditorStyle::default()
                };
                field.update(cx, |field, _| field.set_editor_style(style));
                let field = Input::new(field);
                div()
                    .px(px(11.0))
                    .py(px(8.0))
                    .child(field)
                    .into_any_element()
            }
            // It has its room around it itself, and the corner on that.
            Self::Lines(field) => field.clone().into_any_element(),
        }
    }
}

/// A permission prompt while it shows.
pub(super) struct Asking {
    request: Arc<PermissionRequest>,
    words: Asked,
    shows_all: bool,
    shows_input: bool,
}

impl Composer {
    /// Takes the questions the agent asks now.
    pub(super) fn look_at_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.seen.questions.clone().or_else(|| {
            // Fleet can ask in a message, too.
            let hub = self.hub.as_ref()?;
            let asked = ask::asked(&self.seen)?;
            (hub.done_with.as_ref() != Some(&asked.id)).then(|| Arc::new(asked))
        });
        let id = asked.as_ref().map(|asked| &*asked.id);
        if self.answering.as_ref().map(Answering::id) == id {
            return;
        }
        self.answering = asked.map(Answering::new);
        self.new_own(window, cx);
        cx.notify();
    }

    fn new_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answering = self.answering.as_ref();
        let question = answering.and_then(|a| Some((a.question()?.clone(), a.own().to_owned())));
        let before = self.own.take();
        let had_keyboard = before.is_some_and(|own| own.has_keyboard(window, cx));
        self.own = question
            .filter(|(question, _)| question.allow_other || question.options.is_empty())
            .map(|(question, text)| Own::new(&question, &text, window, cx));
        if let Some(own) = self.own.as_ref().filter(|_| had_keyboard) {
            own.focus(cx).focus(window, cx);
        }
    }

    fn write_own(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(answering) = &mut self.answering {
            answering.write(text);
            cx.notify();
        }
    }

    fn go_on_with_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_own = self.answering.as_ref();
        if has_own.is_some_and(|answering| !answering.own().trim().is_empty()) {
            self.next_question(window, cx);
        }
    }

    /// Goes on with the answer that is there.
    pub(super) fn next_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text.clone();
        let Some(answering) = &mut self.answering else {
            return;
        };
        if !answering.is_answered(&typed) {
            return;
        }
        let step = answering.step();
        let answers = answering.go_on(&typed);
        self.went_on(step, answers, window, cx);
    }

    fn pick_option(&mut self, option: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(answering) = &mut self.answering else {
            return;
        };
        let step = answering.step();
        let is_one = answering.question().is_some_and(|q| !q.multi_select);
        let answers = answering.pick(option);
        if is_one {
            if let Some(own) = &self.own {
                own.empty(window, cx);
            }
            self.went_on(step, answers, window, cx);
        }
        cx.notify();
    }

    /// Shows the next question, or gives the answers to all.
    fn went_on(
        &mut self,
        from: usize,
        answers: Option<Vec<Answer>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(answering) = &self.answering else {
            return;
        };
        if let Some(answers) = answers {
            let id = answering.id().to_owned();
            if ask::is_of_message(&id) {
                // Without having gone out they stay, to be sent again.
                if !self.answer_fleet(&ask::answer(&answers), cx) {
                    return cx.notify();
                }
                self.is_done_with(&id, window, cx);
            } else {
                self.chat.answer_questions(&id, Some(answers));
            }
            self.set_text("", window, cx);
        } else if answering.step() != from {
            self.set_text("", window, cx);
            self.new_own(window, cx);
        }
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(answering) = &mut self.answering {
            answering.go_back();
            self.set_text("", window, cx);
            self.new_own(window, cx);
        }
    }

    fn skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.answering.as_ref().map(|now| now.id().to_owned());
        if let Some(id) = id {
            if !self.is_done_with(&id, window, cx) {
                self.chat.answer_questions(&id, None);
            }
        }
    }

    /// Lets go of the questions in a message of Fleet's. False when these are
    /// the agent's, which waits for the answer.
    fn is_done_with(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(hub) = self.hub.as_mut().filter(|_| ask::is_of_message(id)) else {
            return false;
        };
        hub.done_with = Some(id.to_owned());
        self.look_at_questions(window, cx);
        true
    }

    /// Takes the permission prompt that waits now.
    pub(super) fn look_at_permission(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = self.seen.permission.clone();
        let shown = self.asking.as_ref().map(|asking| asking.request.clone());
        if same_arc(&shown, &request) {
            return;
        }
        self.asking = request.map(|request| {
            let state = self.state.read(cx);
            let server = |slug: &str| state.server_name(&self.session, slug);
            Asking {
                words: asked(&request, &server),
                request,
                shows_all: false,
                shows_input: false,
            }
        });
        // They work wherever the keyboard is, but in a field elsewhere.
        self._hears = self.asking.is_some().then(|| {
            let this = cx.weak_entity();
            let here = window.window_handle();
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() != here {
                    return;
                }
                let Some(always) = allows(&event.keystroke, cx) else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    let is_busy = this.state.read(cx).overlays.read(cx).is_busy();
                    let in_field = window.context_stack().iter().any(|on| on.contains("Input"));
                    // The composer's own field is locked now. Another one, for an
                    // answer say, has its own use for these keys.
                    let is_here = this.field.focus_handle(cx).is_focused(window);
                    let is_elsewhere = in_field && !is_here;
                    if is_busy || is_elsewhere {
                        return;
                    }
                    // Held, it would allow the next prompt, which nobody has read.
                    let is_held = this.state.read(cx).held.was_down();
                    if is_held || this.allow(always) {
                        cx.stop_propagation();
                    }
                });
            })
        });
        cx.notify();
    }

    /// Lets the agent go on, once where that can't be done `always`. False when it
    /// doesn't ask.
    fn allow(&self, always: bool) -> bool {
        let Some(asking) = &self.asking else {
            return false;
        };
        let request = &asking.request;
        let always = always && request.can_always_allow;
        self.chat.answer_permission(&request.id, true, always, None);
        true
    }

    pub(super) fn deny(&self, _: &mut Context<Self>) {
        if let Some(asking) = &self.asking {
            let id = &asking.request.id;
            self.chat.answer_permission(id, false, false, None);
        }
    }

    pub(super) fn question_panel(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let answering = self.answering.as_ref();
        let panel = answering.and_then(|now| self.question(now, palette, window, cx));
        opening("question", panel, window, cx)
    }

    fn question(
        &self,
        answering: &Answering,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let question = answering.question()?;
        let text_width = px(self.width - 2.0 - 26.0);
        let options: Vec<_> = question
            .options
            .iter()
            .enumerate()
            .map(|(nth, option)| {
                let about = option.description.clone().filter(|about| !about.is_empty());
                let on = answering.is_picked(&option.label);
                let place = OptionPlace {
                    nth,
                    on,
                    many: question.multi_select,
                    width: self.width - 28.0 - 24.0 - 27.0,
                };
                self.option(&place, &option.label, about, palette, window, cx)
            })
            .collect();
        let own = self.own.as_ref().map(|own| {
            let on = !answering.own().trim().is_empty();
            let border = option_border(on, palette);
            div()
                .w_full()
                .rounded(px(7.0))
                .border_1()
                .border_color(border)
                .when(on, |own| own.bg(palette.fg(0.07)))
                .text_size(px(sizes::S12_5))
                .text_color(palette.high())
                .child(own.show(palette, cx))
        });
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .mb(px(7.0))
            .child(
                div()
                    .text_size(px(sizes::S10))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.dim())
                    .child(label("QUESTION").spacing(0.03)),
            )
            .children(steps(answering, palette, window, cx));
        Some(
            div()
                .pt(px(12.0))
                .px(px(13.0))
                .pb(px(4.0))
                .child(head)
                .child(
                    div()
                        .mb(px(9.0))
                        .text_size(px(sizes::S13_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.4))
                        .text_color(palette.high())
                        .children(lines(&question.question, Some(text_width))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .children(options)
                        .children(own),
                )
                .child(self.question_actions(answering, palette, cx))
                .child(
                    div()
                        .h(px(1.0))
                        .mt(px(9.0))
                        .mx(px(-13.0))
                        .bg(hsla(palette.theme.color.border.subtle)),
                ),
        )
    }

    fn option(
        &self,
        place: &OptionPlace,
        name: &str,
        about: Option<String>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = ("option", place.nth);
        let on = place.on;
        let picked = name.to_owned();
        window.with_id(id, |window| {
            let hover = Hover::of("hover", window, cx);
            let wash = match (on, hover.is_on(cx)) {
                (true, _) => 0.07,
                (false, true) => 0.04,
                (false, false) => 0.0,
            };
            let wash = faded("wash", palette.fg(wash), QUICK, window, cx);
            let border = faded("border", option_border(on, palette), QUICK, window, cx);
            let ring = if on { palette.high() } else { palette.fg(0.28) };
            let ring = faded("ring", ring, QUICK, window, cx);
            let filled = palette.high().opacity(if on { 1.0 } else { 0.0 });
            let filled = faded("filled", filled, QUICK, window, cx);
            let mark = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(17.0))
                .mt(px(0.5))
                .rounded(px(if place.many { 5.0 } else { 8.5 }))
                .border(px(1.5))
                .border_color(ring)
                .bg(filled)
                .text_color(hsla(palette.theme.color.surface.page))
                .children(on.then(|| icon(Icon::Check, 11.0).stroke(3.0)));
            let color = if on { palette.high() } else { palette.med() };
            let width = px(place.width);
            pressable(id, name.to_owned())
                .items_start()
                .gap(px(10.0))
                .w_full()
                .px(px(11.0))
                .py(px(9.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(border)
                .bg(wash)
                .text_size(px(sizes::S12_5))
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_option(&picked, window, cx);
                }))
                .child(mark)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(relative(1.35))
                                .text_color(color)
                                .children(lines(name, Some(width))),
                        )
                        .children(about.map(|about| {
                            div()
                                .text_size(px(sizes::S11_5))
                                .line_height(relative(1.4))
                                .text_color(palette.dim())
                                .children(lines(&about, Some(width)))
                        })),
                )
                .into_any_element()
        })
    }

    fn question_actions(
        &self,
        answering: &Answering,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let plain = |name: &'static str| {
            pressable(name, name)
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .font_weight(FontWeight::MEDIUM)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(label(name))
        };
        let back = (answering.step() > 0).then(|| {
            plain("Back")
                .text_color(palette.low())
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
        });
        let next = answering.is_answered(&self.text).then(|| {
            plain(if answering.is_last() {
                "Submit"
            } else {
                "Next"
            })
            .px(px(14.0))
            .border_1()
            .border_color(palette.high())
            .bg(palette.high())
            .text_color(hsla(palette.theme.color.surface.page))
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, window, cx| this.next_question(window, cx)))
        });
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .mt(px(4.0))
            .min_h(px(26.0))
            .text_size(px(sizes::S12))
            .child(
                plain("Skip")
                    .text_color(palette.dim())
                    .on_click(cx.listener(|this, _, window, cx| this.skip(window, cx))),
            )
            .children(back)
            .child(div().flex_1())
            .children(next)
    }

    pub(super) fn permission_panel(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = self
            .asking
            .as_ref()
            .map(|asking| self.permission(asking, palette, window, cx));
        opening("permission", panel, window, cx)
    }

    fn permission(
        &self,
        asking: &Asking,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let words = &asking.words;
        let question = div()
            .flex()
            .items_start()
            .gap(px(10.0))
            .mb(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(sizes::S14))
                    .text_color(palette.high())
                    .child(label(words.question.clone()).spacing(-0.005)),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    // Its letters then stand on the line of the question's.
                    .mt(px(2.0))
                    .text_size(px(sizes::S11_5))
                    .text_color(palette.dim())
                    .child(label(words.tool.clone()).cut()),
            );
        let within = f32::from(window.viewport_size().height);
        let mono = mono(cx);
        let boxed = |id: &'static str, text: &str, most: f32| {
            div()
                .id(id)
                .w_full()
                .max_h(px(most))
                .overflow_y_scroll()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(palette.fg(0.06))
                .bg(palette.fg(0.035))
                .font_family(mono.clone())
                .text_size(px(sizes::S12_5))
                .line_height(relative(1.55))
                .text_color(palette.med())
                .children(lines(text, Some(px(self.width - 2.0 - 28.0 - 22.0))))
        };
        let is_short = words.is_long && !asking.shows_all;
        let detail = (!words.detail.is_empty()).then(|| {
            boxed(
                "detail",
                &words.detail,
                if is_short { 168.0 } else { within * 0.5 },
            )
        });
        let toggle = |name: String| {
            let title = SharedString::from(name);
            pressable(title.clone(), title.clone())
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .text_size(px(sizes::S11_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.dim())
                .hover(|toggle| toggle.text_color(palette.high()))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(label(title))
        };
        let all = words.is_long.then(|| {
            toggle(if asking.shows_all {
                "Show less".to_owned()
            } else {
                format!("Show all · {} lines", words.lines)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(asking) = &mut this.asking {
                    asking.shows_all = !asking.shows_all;
                    cx.notify();
                }
            }))
        });
        let input = words.input.as_ref().map(|_| {
            toggle("Full input".to_owned()).on_click(cx.listener(|this, _, _, cx| {
                if let Some(asking) = &mut this.asking {
                    asking.shows_input = !asking.shows_input;
                    cx.notify();
                }
            }))
        });
        let has_toggles = all.is_some() || input.is_some();
        let toggles = has_toggles.then(|| {
            div()
                .flex()
                .gap(px(4.0))
                .mt(px(4.0))
                .children(all)
                .children(input)
        });
        let whole = words.input.as_ref().filter(|_| asking.shows_input);
        let whole = whole.map(|input| boxed("input", input, within * 0.4).mt(px(4.0)));
        div()
            .pt(px(12.0))
            .px(px(14.0))
            .pb(px(10.0))
            .border_b_1()
            .border_color(palette.fg(0.07))
            .child(question)
            .child(
                div()
                    .mb(px(8.0))
                    .children(detail)
                    .children(toggles)
                    .children(whole),
            )
            .child(self.permission_actions(asking, palette, window, cx))
    }

    fn permission_actions(
        &self,
        asking: &Asking,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut action = |name: &'static str, keys: &'static str, is_primary: bool| {
            window.with_id(name, |window| {
                let hover = Hover::of("hover", window, cx);
                let on = hover.is_on(cx);
                let wash = match (is_primary, on) {
                    (true, true) => 0.18,
                    (true, false) => 0.12,
                    (false, true) => 0.06,
                    (false, false) => 0.0,
                };
                let color = if is_primary || on {
                    palette.high()
                } else {
                    palette.low()
                };
                let quick = Duration::from_millis(150);
                let wash = faded("wash", palette.fg(wash), quick, window, cx);
                let color = faded("color", color, quick, window, cx);
                pressable(name, name)
                    .h(px(28.0))
                    .gap(px(7.0))
                    .px(px(11.0))
                    .rounded(px(8.0))
                    .bg(wash)
                    .text_size(px(sizes::S12_5))
                    .text_color(color)
                    .on_hover(hover.listen())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(label(name))
                    .child(
                        div()
                            .text_size(px(sizes::S10_5))
                            .text_color(palette.dim())
                            .child(label(keys)),
                    )
            })
        };
        let deny = action("Deny", "Esc", false);
        let always = asking
            .request
            .can_always_allow
            .then(|| action("Always allow", "Ctrl+Shift+Enter", false));
        let allow = action("Allow", "Ctrl+Enter", true);
        let once = "Allow this exact command or path every time for this agent";
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(deny.on_click(cx.listener(|this, _, _, cx| this.deny(cx))))
            .child(div().flex_1())
            .children(always.map(|always| {
                titled(always, once).on_click(cx.listener(|this, _, _, _| {
                    this.allow(true);
                }))
            }))
            .child(allow.on_click(cx.listener(|this, _, _, _| {
                this.allow(false);
            })))
    }
}

/// Whether a key allows what the agent asks for, and then whether always.
fn allows(key: &Keystroke, cx: &App) -> Option<bool> {
    let held = &key.modifiers;
    let is_it = key.key == "enter" && held.secondary(cx) && !held.alt;
    is_it.then_some(held.shift)
}

/// Where an option is, and how it looks.
struct OptionPlace {
    nth: usize,
    on: bool,
    many: bool,
    /// How wide its text can be.
    width: f32,
}

fn option_border(on: bool, palette: Palette) -> gpui::Hsla {
    let border = palette.theme.color.border;
    hsla(if on { border.strong } else { border.subtle })
}

/// Which question it is of how many.
fn steps(
    answering: &Answering,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> Option<Div> {
    let (step, count) = (answering.step(), answering.count());
    if count < 2 {
        return None;
    }
    let slow = Duration::from_millis(200);
    let dots: Vec<_> = (0..count)
        .map(|nth| {
            let color = match nth.cmp(&step) {
                std::cmp::Ordering::Less => palette.low(),
                std::cmp::Ordering::Equal => palette.high(),
                std::cmp::Ordering::Greater => palette.fg(0.18),
            };
            window.with_id(("step", nth), |window| {
                let width = if nth == step { 14.0 } else { 5.0 };
                let width = transition("width", width, over(slow, easing::EASE), window, cx);
                let color = faded("color", color, slow, window, cx);
                div().w(px(width)).h(px(5.0)).rounded(px(3.0)).bg(color)
            })
        })
        .collect();
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .children(dots)
            .child(
                div()
                    .ml(px(4.0))
                    .font_family(mono(cx))
                    .text_size(px(sizes::S10_5))
                    .text_color(palette.dim())
                    .child(label(format!("{}/{count}", step + 1))),
            ),
    )
}

/// `text` with its own line breaks, each line wrapped at `width`.
fn lines(text: &str, width: Option<gpui::Pixels>) -> Vec<AnyElement> {
    text.split('\n')
        .map(|line| {
            // An empty line is as high as any other.
            let line = if line.is_empty() { " " } else { line };
            let line = paragraph(line.trim_end_matches('\r').to_owned());
            match width {
                Some(width) => line.within(width).into_any_element(),
                None => line.into_any_element(),
            }
        })
        .collect()
}

/// A panel over the field: its height opens. It closes at once.
fn opening(
    id: &'static str,
    panel: Option<Div>,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> AnyElement {
    window.with_id(id, |window| {
        let to = if panel.is_some() { 1.0 } else { 0.0 };
        let open = transition("open", to, over(OPENS, easing::ARRIVE), window, cx);
        let Some(panel) = panel else {
            return div().into_any_element();
        };
        MotionReveal::new(id, open, panel.into_any_element()).into_any_element()
    })
}
