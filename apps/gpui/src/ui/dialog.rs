//! A question over the whole window (`ui/confirm-dialog.tsx`), and the one
//! with a field, which the React UI leaves to the browser (`prompt`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, relative, rgba, Animation, AnimationExt as _, AnyElement, App, Context,
    DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    Pixels, SharedString, Stateful, Window,
};
use gpui_base::input::{InputEvent, InputState};

use crate::shell::Cancel;
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_ring, pressable};
use crate::ui::field;
use crate::ui::text::{label, paragraph};

const FADES: Duration = Duration::from_millis(160);
const POPS: Duration = Duration::from_millis(220);
const WIDTH: f32 = 380.0;
const PADDING: f32 = 18.0;
/// The least room between the panel and the window's edges.
const AROUND: f32 = 20.0;

/// What a dialog asks.
#[derive(Default)]
pub struct Question {
    pub title: SharedString,
    pub message: Option<SharedString>,
    /// The button that agrees.
    pub agree: SharedString,
    pub is_destructive: bool,
    /// Nothing to choose: only the button that agrees.
    pub is_notice: bool,
    /// A field to fill in, and what is in it at first.
    pub field: Option<SharedString>,
    /// How much of that is selected, in bytes, or all of it.
    pub selected: Option<usize>,
    /// Why what is in the field won't do.
    pub check: Option<fn(&str) -> Option<&'static str>>,
}

/// Called when the user agrees, with what is in the field.
pub type Answer = Box<dyn FnOnce(SharedString, &mut Window, &mut App)>;

pub struct Dialog {
    question: Question,
    answer: Option<Answer>,
    field: Option<Entity<InputState>>,
    problem: Option<&'static str>,
    agree: FocusHandle,
    cancel: FocusHandle,
}

impl EventEmitter<DismissEvent> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.field {
            Some(field) => field.read(cx).focus_handle(cx),
            None => self.agree.clone(),
        }
    }
}

impl Dialog {
    pub fn new(
        question: Question,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = question.field.clone().map(|filled| {
            let state = field::field("", window, cx);
            state.update(cx, |state, cx| {
                state.set_value(filled, window, cx);
                state.select_all(window, cx);
                if let Some(selected) = question.selected {
                    state.set_selected_range(0..selected, cx);
                }
            });
            cx.subscribe_in(&state, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.agree(window, cx),
                InputEvent::Change => {
                    this.problem = None;
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => {}
            })
            .detach();
            state
        });
        Self {
            question,
            answer: Some(answer),
            field,
            problem: None,
            agree: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
        }
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.field.as_ref().map(|field| field.read(cx).value());
        let check = self.question.check.zip(typed.as_ref());
        self.problem = check.and_then(|(check, typed)| check(typed.trim()));
        if self.problem.is_some() {
            return cx.notify();
        }
        cx.emit(DismissEvent);
        if let Some(answer) = self.answer.take() {
            // After this dialog is gone: the answer may open another.
            window.defer(cx, move |window, cx| {
                answer(typed.unwrap_or_default(), window, cx);
            });
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A focused button takes its own.
        let on_button = self.cancel.is_focused(window) || self.agree.is_focused(window);
        if event.keystroke.key == "enter" && !on_button {
            cx.stop_propagation();
            self.agree(window, cx);
        }
    }

    fn buttons(&self, palette: Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let agree = button("agree", &self.question.agree, &self.agree, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.agree(window, cx)));
        let agree = if self.question.is_destructive {
            agree
                .bg(rgba(0xf8_71_71_29))
                .border_color(rgba(0xf8_71_71_59))
                .text_color(gpui::rgb(0xfc_a5_a5))
                .hover(|style| style.bg(rgba(0xf8_71_71_38)))
        } else {
            agreeing(agree, palette)
        };
        let cancel = (!self.question.is_notice).then(|| {
            button("cancel", &"Cancel".into(), &self.cancel, window, cx)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
        });
        buttons(cancel, agree)
    }
}

/// One of the buttons under a question.
pub fn button(
    id: &'static str,
    name: &SharedString,
    focus: &FocusHandle,
    window: &Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = palette(window, cx);
    let is_ringed = is_ringed(focus, window, cx);
    pressable(id, name.clone())
        .track_focus(focus)
        .justify_center()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.sidebar))
        .text_size(px(11.5))
        .line_height(relative(1.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.med())
        .child(label(name.clone()))
        .relative()
        .children(own_ring(is_ringed, 7.0, 1.0))
}

/// As the one that agrees looks.
pub fn agreeing(button: Stateful<Div>, palette: Palette) -> Stateful<Div> {
    button
        .bg(hsla(palette.theme.color.surface.active))
        .text_color(palette.high())
}

/// The buttons, at the end of the panel.
pub fn buttons(cancel: Option<Stateful<Div>>, agree: Stateful<Div>) -> Div {
    div()
        .flex()
        .justify_end()
        .gap(px(6.0))
        .mt(px(18.0))
        .children(cancel)
        .child(agree)
}

/// How wide the text in the panel is.
pub fn text_width(window: &Window) -> Pixels {
    let width = (window.viewport_size().width - px(2.0 * AROUND)).min(px(WIDTH));
    width - px(2.0 * (1.0 + PADDING))
}

/// The panel of a question, with `content` under what it asks. It comes in
/// from a little below.
pub fn panel(
    title: SharedString,
    message: Option<SharedString>,
    content: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let palette = palette(window, cx);
    let title = paragraph(title).spacing(-0.005).within(text_width(window));
    div()
        .id("panel")
        .occlude()
        .relative()
        .w_full()
        .max_w(px(WIDTH))
        .p(px(PADDING))
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.sidebar))
        .bg(hsla(palette.theme.color.surface.sidebar))
        .shadow(palette.shadows(palette.theme.shadow.confirm))
        // A press on the panel isn't one on what is around it.
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .text_size(px(14.0))
                .line_height(relative(1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(title),
        )
        .children(message.map(|message| {
            div()
                .mt(px(6.0))
                .text_size(px(12.0))
                .line_height(relative(1.5))
                .text_color(palette.dim())
                .child(paragraph(message))
        }))
        .children(content)
        .with_animation(
            "pop",
            Animation::new(POPS).with_easing(curve(easing::ARRIVE)),
            |panel, time| panel.opacity(time).top(px(8.0 * (1.0 - time))),
        )
}

/// What is around the panel, over the whole window.
pub fn scrim(panel: impl IntoElement) -> Stateful<Div> {
    div()
        .id("scrim")
        .occlude()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(AROUND))
        .bg(gpui::black().opacity(0.55))
        .child(panel)
}

pub fn coming_in(scrim: Stateful<Div>) -> impl IntoElement {
    scrim.with_animation(
        "fade",
        Animation::new(FADES).with_easing(curve(easing::EASE_OUT)),
        |scrim, time| scrim.opacity(time),
    )
}

/// A box in the panel, with the room around its content.
pub fn boxed([y, x, radius]: [f32; 3], palette: Palette) -> Div {
    div()
        .mt(px(12.0))
        .py(px(y))
        .px(px(x))
        .rounded(px(radius))
        .border_1()
        .border_color(hsla(palette.theme.color.border.sidebar))
        .bg(palette.srf())
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let is_checked = self.question.check.is_some();
        let field = self.field.clone().map(|field| {
            boxed([5.0, 10.0, 8.0], palette)
                .when(is_checked, |field| field.mt(px(12.0)))
                .text_size(px(12.5))
                .text_color(palette.high())
                .child(field::show(&field, palette, cx))
                .into_any_element()
        });
        let buttons = self.buttons(palette, window, cx).into_any_element();
        let problem = self.problem.map(|problem| {
            div()
                .mt(px(6.0))
                .text_size(px(11.5))
                .text_color(gpui::rgb(0xfc_a5_a5))
                .child(label(problem))
                .into_any_element()
        });
        let content = field.into_iter().chain(problem).chain([buttons]).collect();
        let (title, message) = (self.question.title.clone(), self.question.message.clone());
        coming_in(
            scrim(panel(title, message, content, window, cx))
                .on_key_down(cx.listener(Self::on_key))
                .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    // What is typed isn't lost by a press beside it.
                    if !is_checked {
                        cx.emit(DismissEvent);
                    }
                })),
        )
    }
}
