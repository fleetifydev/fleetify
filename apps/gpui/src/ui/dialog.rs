//! A question over the whole window (`ui/confirm-dialog.tsx`), and the one
//! with a field, which the React UI leaves to the browser (`prompt`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, relative, rgba, Animation, AnimationExt as _, App, Context, DismissEvent,
    Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, SharedString,
    Stateful, Window,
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
}

/// Called when the user agrees, with what is in the field.
pub type Answer = Box<dyn FnOnce(SharedString, &mut Window, &mut App)>;

pub struct Dialog {
    question: Question,
    answer: Option<Answer>,
    field: Option<Entity<InputState>>,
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
            });
            cx.subscribe_in(&state, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.agree(window, cx);
                }
            })
            .detach();
            state
        });
        Self {
            question,
            answer: Some(answer),
            field,
            agree: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
        }
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.field.as_ref().map(|field| field.read(cx).value());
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
        let border = hsla(palette.theme.color.border.sidebar);
        let [on_agree, on_cancel] =
            [&self.agree, &self.cancel].map(|focus| is_ringed(focus, window, cx));
        let button =
            |id: &'static str, name: &SharedString, focus: &FocusHandle, on| -> Stateful<Div> {
                pressable(id, name.clone())
                    .track_focus(focus)
                    .justify_center()
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(border)
                    .text_size(px(11.5))
                    .line_height(relative(1.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(name.clone()))
                    .relative()
                    .children(own_ring(on, 7.0, 1.0))
            };
        let agree = button("agree", &self.question.agree, &self.agree, on_agree)
            .on_click(cx.listener(|this, _, window, cx| this.agree(window, cx)));
        let agree = if self.question.is_destructive {
            agree
                .bg(rgba(0xf8_71_71_29))
                .border_color(rgba(0xf8_71_71_59))
                .text_color(gpui::rgb(0xfc_a5_a5))
                .hover(|style| style.bg(rgba(0xf8_71_71_38)))
        } else {
            agree
                .bg(hsla(palette.theme.color.surface.active))
                .text_color(palette.high())
        };
        div()
            .flex()
            .justify_end()
            .gap(px(6.0))
            .mt(px(18.0))
            .when(!self.question.is_notice, |buttons| {
                buttons.child(
                    button("cancel", &"Cancel".into(), &self.cancel, on_cancel)
                        .text_color(palette.med())
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
            })
            .child(agree)
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let field = self.field.clone();
        let field = field.map(|field| field::show(&field, palette, cx).into_any_element());
        let border = hsla(palette.theme.color.border.sidebar);
        let width = (window.viewport_size().width - px(2.0 * AROUND)).min(px(WIDTH));
        let within = width - px(2.0 * (1.0 + PADDING));
        let panel = div()
            .id("panel")
            .occlude()
            .relative()
            .w_full()
            .max_w(px(WIDTH))
            .p(px(PADDING))
            .rounded(px(12.0))
            .border_1()
            .border_color(border)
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
                    .child(
                        paragraph(self.question.title.clone())
                            .spacing(-0.005)
                            .within(within),
                    ),
            )
            .children(self.question.message.clone().map(|message| {
                div()
                    .mt(px(6.0))
                    .text_size(px(12.0))
                    .line_height(relative(1.5))
                    .text_color(palette.dim())
                    .child(paragraph(message))
            }))
            .children(field.map(|field| {
                div()
                    .mt(px(12.0))
                    .py(px(5.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(border)
                    .bg(palette.srf())
                    .text_size(px(12.5))
                    .text_color(palette.high())
                    .child(field)
            }))
            .child(self.buttons(palette, window, cx))
            .with_animation(
                "pop",
                Animation::new(POPS).with_easing(curve(easing::ARRIVE)),
                |panel, time| panel.opacity(time).top(px(8.0 * (1.0 - time))),
            );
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
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(panel)
            .with_animation(
                "fade",
                Animation::new(FADES).with_easing(curve(easing::EASE_OUT)),
                |scrim, time| scrim.opacity(time),
            )
    }
}
