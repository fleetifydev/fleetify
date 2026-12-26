//! Questions about a session beside its chat
//! (`workspace/panes/side-chat-view.tsx`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_host::side_chat::SideChats;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Transcript};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::observe::Shown;
use fleetify_viewmodel::workspace::side_chat::{
    hint, intro, SideChat, SideState, SideTurn, SUGGESTIONS,
};
use gpui::{
    canvas, div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, ClipboardItem,
    Context, Div, Entity, FocusHandle, Focusable as _, FontWeight, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, SharedString, Task, Window,
};
use gpui_base::input::{Escape, InputEditorStyle, InputEvent, TextareaState};

use super::head_button;
use crate::assets::{mono, Icon};
use crate::chat::ink::{whole, Ink, Kept, Measure};
use crate::chat::markdown::markdown;
use crate::chat::transcript::CopySelection;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::field::{area, show_area};
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::selection::Texts;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const SIZE: f32 = 14.0;
const LINE: f32 = 21.0;
/// How many lines of the field show at most, under 13 px and over 4.
const MOST_LINES: usize = 7;
const HIGHEST: f32 = 180.0;
/// Beside the turns.
const BESIDE: f32 = 18.0;
const GREEN: u32 = 0x003f_b950;

pub struct SideChatView {
    state: Entity<AppState>,
    session: String,
    chats: SideChats,
    now: Arc<SideChat>,
    /// The chat that it is beside.
    chat: Shown<Transcript>,
    field: Entity<TextareaState>,
    /// On the turns, while something of them is selected.
    focus: FocusHandle,
    texts: Texts,
    is_selecting: bool,
    kept: Rc<Kept>,
    scroll: SmoothScroll,
    width: f32,
    _follows: [Task<()>; 2],
}

impl SideChatView {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chats = state.read(cx).side_chats.clone();
        let mut asked = chats.watch(session);
        let now = asked.borrow_and_update().clone();
        let follows = cx.spawn(async move |this, cx| {
            while asked.changed().await.is_ok() {
                let now = asked.borrow_and_update().clone();
                let told = this.update(cx, |this: &mut Self, cx| {
                    this.now = now;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        let chat = state.update(cx, |state, cx| state.chat(session, cx));
        let beside = cx.spawn(async move |this, cx| follow_chat(chat, this, cx).await);
        let field = cx.new(|cx| {
            area(window, cx)
                .auto_grow(1, MOST_LINES)
                .submit_on_enter(true)
        });
        cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
            InputEvent::PressEnter { .. } => {}
        })
        .detach();
        let scroll = SmoothScroll::default();
        scroll.keep_end();
        Self {
            state,
            session: session.to_owned(),
            chats,
            now,
            chat: Shown::default(),
            field,
            focus: cx.focus_handle(),
            texts: Texts::default(),
            is_selecting: false,
            kept: Rc::default(),
            scroll,
            width: 0.0,
            _follows: [follows, beside],
        }
    }

    /// The field gets the keyboard, once it is drawn.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.field.read(cx).focus_handle(cx);
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.field.read(cx).value();
        self.ask(&question, window, cx);
    }

    /// One that isn't started yet has no agent to ask.
    fn is_draft(&self) -> bool {
        self.session == draft::ID
    }

    fn ask(&mut self, question: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_draft() && self.chats.ask(&self.session, question) {
            self.scroll.keep_end();
            self.field
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.focus(window, cx);
        }
    }

    /// What is beside the panel's buttons while there is something to forget.
    pub fn options(&self, palette: Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.now.turns().is_empty() {
            return None;
        }
        let again = head_button("New side chat", Icon::RotateCcw, 15.0, false, palette);
        Some(again.on_click(cx.listener(|this, _, window, cx| {
            this.chats.clear(&this.session);
            this.texts.clear();
            this.focus(window, cx);
        })))
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.default_prevented() {
            return;
        }
        window.prevent_default();
        self.focus.focus(window, cx);
        self.texts.press(event.position, event.click_count);
        self.is_selecting = true;
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.is_selecting {
            return;
        }
        // The release was somewhere it wasn't heard.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.release(cx);
        }
        self.texts.drag(event.position);
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.is_selecting) {
            self.texts.release();
            cx.notify();
        }
    }

    fn is_working(&self) -> bool {
        self.chat.snapshot.turn.running
    }

    fn intro(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let can_ask = !self.is_draft() && !self.chat.snapshot.messages.is_empty();
        let room = self.width - 40.0;
        let suggestions = SUGGESTIONS.map(|asks| {
            let suggestion = pressable(asks, asks)
                .w_full()
                .min_h(px(38.0))
                .px(px(13.0))
                .py(px(8.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(hsla(palette.theme.color.border.subtle))
                .text_size(px(13.0))
                .line_height(relative(1.4))
                .text_color(palette.med())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(paragraph(asks).within(px(room - 28.0)));
            if !can_ask {
                return suggestion.opacity(0.45).cursor_default();
            }
            suggestion
                .hover(|suggestion| {
                    suggestion
                        .bg(palette.fg(0.045))
                        .border_color(hsla(palette.theme.color.border.strong))
                        .text_color(palette.high())
                })
                .on_click(cx.listener(move |this, _, window, cx| this.ask(asks, window, cx)))
        });
        let says = intro(self.is_working());
        div()
            .mt_auto()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.0))
            .pt(px(24.0))
            .px(px(20.0))
            .pb(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(32.0))
                    .mb(px(6.0))
                    .rounded(px(10.0))
                    .bg(palette.fg(0.06))
                    .text_color(palette.med())
                    .child(icon(Icon::MessagesSquare, 17.0).stroke(1.6)),
            )
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("Ask on the side").spacing(-0.012)),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(relative(1.55))
                    .text_color(palette.dim())
                    .child(paragraph(says).within(px(room.min(380.0)))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(6.0))
                    .mt(px(14.0))
                    .children(suggestions),
            )
    }

    fn turn(
        &self,
        nth: usize,
        turn: &SideTurn,
        ink: &Ink,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let room = self.width - 2.0 * BESIDE;
        let ink = ink.of_item(nth, None);
        let own = ink.plain(turn.question.clone(), palette.high());
        let question = div().flex().justify_end().child(
            div()
                .max_w(px(room * 0.85))
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(18.0))
                .bg(palette.fg(0.08))
                .text_size(px(SIZE))
                .line_height(relative(1.5))
                .child(own),
        );
        let answer = if !turn.answer.is_empty() {
            let text = markdown(&turn.answer.clone().into(), &ink, window, cx);
            Some(whole(vec![text], 0.0, palette.scale))
        } else if turn.state == SideState::Asking {
            let waits = div()
                // It stands on the line of a larger text.
                .pt(px(2.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(13.0))
                .line_height(relative(1.65))
                .text_color(palette.dim())
                .child(pulsing(
                    "waits",
                    1200,
                    7.0,
                    palette.med(),
                    cx.reduce_motion(),
                ))
                .child(label("Reading the session…"));
            Some(waits.into_any_element())
        } else {
            None
        };
        // What stands first has no space above it.
        let above = |space: f32| px(if answer.is_some() { space } else { 0.0 });
        let note = match &turn.state {
            SideState::Failed { why } => {
                let color: Hsla = gpui::rgb(palette.pick(0xe5735f, 0xc4432b)).into();
                let wash = Hsla::from(gpui::rgb(0x00e5_735f)).opacity(0.08);
                Some(
                    div()
                        .mt(above(6.0))
                        .px(px(12.0))
                        .py(px(9.0))
                        .rounded(px(10.0))
                        .bg(wash)
                        .text_size(px(13.0))
                        .line_height(relative(1.5))
                        .child(ink.plain(why.clone(), color)),
                )
            }
            SideState::Stopped => Some(
                div()
                    .mt(above(4.0))
                    .text_size(px(12.0))
                    .line_height(relative(1.65))
                    .text_color(palette.dim())
                    .child(label("Stopped")),
            ),
            SideState::Asking | SideState::Done => None,
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(12.0))
            .child(question)
            .child(div().children(answer).children(note))
    }

    fn turns(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ink = Ink::new(
            palette,
            mono(cx),
            self.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            self.session.as_str().into(),
            self.width - 2.0 * BESIDE,
        )
        .measured(Measure::ASIDE);
        let mut shown = Vec::new();
        for (nth, turn) in self.now.turns().iter().enumerate() {
            shown.push(self.turn(nth, turn, &ink, palette, window, cx));
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(24.0))
            .pt(px(20.0))
            .px(px(BESIDE))
            .pb(px(16.0))
            .children(shown)
    }

    fn button(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_asking = self.now.is_asking();
        let is_ready = !self.is_draft() && !self.field.read(cx).value().trim().is_empty();
        let name = if is_asking { "Stop" } else { "Ask" };
        let button = pressable("ask", name)
            .flex_none()
            .justify_center()
            .size(px(28.0))
            .rounded(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        let red = Hsla::from(gpui::rgb(crate::fleet::RED));
        let button = if is_asking {
            let edge = gpui::BoxShadow {
                inset: true,
                ..cast(red.opacity(0.2), [0.0, 0.0], 0.0, 1.0)
            };
            button
                .bg(red.opacity(0.12))
                .shadow(vec![edge])
                .hover(|button| button.bg(red.opacity(0.18)))
                .child(div().size(px(9.0)).rounded(px(0.75)).bg(red))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.chats.stop(&this.session);
                }))
        } else if is_ready {
            button
                .bg(hsla(palette.theme.color.button.primary))
                .text_color(hsla(palette.theme.color.button.on_primary))
                .child(icon(Icon::ArrowUp, 15.0).stroke(2.2))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.send(window, cx);
                }))
        } else {
            button
                .cursor_default()
                .bg(palette.fg(0.08))
                .text_color(palette.med())
                .child(icon(Icon::ArrowUp, 15.0).stroke(2.2))
        };
        titled(button, name)
    }

    fn foot(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_draft = self.is_draft();
        self.field.update(cx, |field, cx| {
            field.set_disabled(is_draft, cx);
            field.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                muted_foreground: palette.dim(),
                caret: palette.high(),
                selection: palette.fg(0.2),
                ..InputEditorStyle::default()
            });
        });
        let is_working = self.is_working();
        let focus = self.field.read(cx).focus_handle(cx);
        let has_keyboard = focus.is_focused(window);
        let is_empty = self.field.read(cx).value().is_empty();
        let title = self.state.read(cx).session(&self.session);
        let title = title.map_or_else(String::new, |session| session.title.clone());
        let says = is_empty.then(|| {
            div()
                .absolute()
                .top(px(13.0))
                .left(px(16.0))
                .right(px(16.0))
                .flex()
                .text_size(px(SIZE))
                .line_height(px(LINE))
                .text_color(palette.dim())
                .child(label(hint(&title)).cut())
        });
        let field = div()
            .relative()
            .max_h(px(HIGHEST))
            .pt(px(13.0))
            .pb(px(4.0))
            .pl(px(16.0))
            .pr(px(16.0))
            .text_size(px(SIZE))
            .line_height(px(LINE))
            .children(says)
            // GPUI's baseline is a pixel under a browser's.
            .child(div().relative().top(px(-1.0)).child(show_area(&self.field)));
        let live = is_working.then(|| {
            let green = Hsla::from(gpui::rgb(GREEN));
            let around = div()
                .absolute()
                .inset(px(-3.0))
                .rounded_full()
                .bg(green.opacity(0.16));
            div().relative().flex_none().child(around).child(pulsing(
                "works",
                1600,
                6.0,
                green,
                cx.reduce_motion(),
            ))
        });
        let is = if is_working {
            "Agent working"
        } else {
            "Side chat"
        };
        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(40.0))
            .pt(px(4.0))
            .pr(px(8.0))
            .pb(px(8.0))
            .pl(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(palette.dim())
                    .children(live)
                    .child(label(is))
                    .child(div().text_color(palette.ghost()).child(label("·")))
                    .child(
                        div()
                            .min_w_0()
                            .text_color(palette.ghost())
                            .child(label("no tools, not saved to the chat").cut()),
                    ),
            )
            .child(self.button(palette, cx));
        let edge = if has_keyboard {
            palette.theme.color.border.strong
        } else {
            palette.theme.color.border.subtle
        };
        let mut lit = cast(
            palette.fg(if has_keyboard { 0.05 } else { 0.04 }),
            [0.0, 1.0],
            0.0,
            0.0,
        );
        lit.inset = true;
        // As a shadow it would show through the ground.
        let ring = has_keyboard.then(|| {
            div()
                .absolute()
                .inset(px(-2.0))
                .rounded(px(19.0))
                .border_1()
                .border_color(palette.fg(0.06))
        });
        let ground = hsla(palette.theme.color.surface.sidebar).opacity(0.62);
        div()
            .flex_none()
            .pt(px(6.0))
            .px(px(14.0))
            .pb(px(14.0))
            .child(
                div()
                    .id("side question")
                    .relative()
                    .flex()
                    .flex_col()
                    .rounded(px(18.0))
                    .border_1()
                    .border_color(hsla(edge))
                    .bg(ground)
                    .shadow(vec![lit])
                    .cursor_text()
                    // Here it is for nothing in the chat beside.
                    .capture_action(|_: &Escape, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| focus.focus(window, cx))
                    .children(ring)
                    .child(field)
                    .child(bar),
            )
    }
}

/// Hears what the chat does that a side chat is beside.
async fn follow_chat(
    chat: ChatTranscriptVm,
    this: gpui::WeakEntity<SideChatView>,
    cx: &mut gpui::AsyncApp,
) {
    loop {
        let mut changes = chat.transcript().subscribe();
        loop {
            let Some(update) = changes.next().await else {
                return;
            };
            let kept = this.update(cx, |this, cx| {
                let before = (this.is_working(), this.chat.snapshot.messages.is_empty());
                let kept = this.chat.update(update);
                // A chat changes with each word that is written in it.
                if before != (this.is_working(), this.chat.snapshot.messages.is_empty()) {
                    cx.notify();
                }
                kept
            });
            match kept {
                Ok(Ok(())) => {}
                // An update was missed: a new subscription starts from the whole.
                Ok(Err(_)) => break,
                Err(_) => return,
            }
        }
    }
}

/// A dot that comes and goes (`sc-pulse`).
fn pulsing(name: &'static str, takes: u64, size: f32, color: Hsla, is_still: bool) -> AnyElement {
    let dot = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size));
    let core = div().rounded_full().bg(color);
    if is_still {
        return dot.child(core.size(px(size))).into_any_element();
    }
    let along = curve(easing::EASE_IN_OUT);
    let pulses = Animation::new(Duration::from_millis(takes))
        .repeat()
        .with_max_fps(30.0);
    dot.child(core.with_animation(name, pulses, move |core, time| {
        // There and back, each half of it along the curve.
        let there = along(1.0 - (2.0 * time - 1.0).abs());
        core.opacity(0.25 + 0.75 * there)
            .size(px(size * (0.8 + 0.2 * there)))
    }))
    .into_any_element()
}

impl Render for SideChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.texts.begin();
        let palette = palette(window, cx);
        let this = cx.weak_entity();
        // Lines are broken by the width, which is only known once it is laid out.
        let measured = canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                let _ = this.update(cx, |this, cx| {
                    if this.width != width {
                        this.width = width;
                        let this = cx.weak_entity();
                        cx.defer(move |cx| {
                            let _ = this.update(cx, |_, cx| cx.notify());
                        });
                    }
                });
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0();
        if self.width <= 0.0 {
            return div().relative().size_full().child(measured);
        }
        let is_empty = self.now.turns().is_empty();
        let content = if is_empty {
            self.intro(palette, cx)
        } else {
            self.turns(palette, window, cx)
        };
        let area = self
            .scroll
            .area(SharedString::from(self.session.clone()), window, cx);
        let list = area.child(div().flex().flex_col().w_full().min_h_full().child(content));
        let list = self
            .scroll
            .with_thumb("side chat", list, palette)
            .key_context("Transcript")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| {
                if let Some(text) = this.texts.selected() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.press(event, window, cx)),
            )
            .on_mouse_move(cx.listener(|this, event, _, cx| this.drag(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.release(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.release(cx)),
            )
            .flex_1()
            .min_h_0()
            .child(self.scroll.keeper());
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(measured)
            .child(list)
            .child(self.foot(palette, window, cx))
    }
}
