//! What a routine's agent is told, and what it may do without asking.

use std::time::Duration;

use fleetify_host::session_removal::is_terminal_linked;
use fleetify_viewmodel::agents::modes;
use fleetify_viewmodel::chat::composer::enhanced_text;
use fleetify_viewmodel::chat::EnhanceError;
use gpui::{
    canvas, div, prelude::*, px, Context, Div, FontWeight, Hsla, KeyDownEvent, MouseButton,
    SharedString, Stateful, Task, Window,
};

use super::RoutineForm;
use crate::assets::Icon;
use crate::plugins::kit::{button, edge, surface, Skin};
use crate::settings::parts::{Tone, Tones};
use crate::theme::Palette;
use crate::ui::body::Look;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;
use crate::ui::trace::trace;

pub(super) const LOOK: Look = Look {
    frame: |palette, _| {
        div()
            .min_w_0()
            .py(px(10.0))
            .px(px(12.0))
            .text_size(px(12.0))
            .line_height(gpui::relative(1.55))
            .text_color(palette.high())
    },
    hint: Some(
        "What should this routine do? e.g. Summarize my unread emails and draft replies to the \
         urgent ones. Or: post a daily standup to #team based on yesterday's commits.",
    ),
    lines: 4,
    line: 18.6,
    least: 64.0,
};

const FADES: Duration = Duration::from_millis(120);
/// How long it says what became of the enhancing.
const SAYS: Duration = Duration::from_secs(6);
/// Of the wand while it works.
const BUSY: u32 = 0x60_a5_fa;

/// Whether an agent writes the instructions better.
#[derive(Default)]
pub(super) enum Enhanced {
    #[default]
    No,
    Underway,
    /// It has, and this was there before.
    Instead(String),
    Says(&'static str),
}

/// A small button in the field's foot.
fn small(text: Hsla, lit: Hsla, fill: Hsla, palette: Palette) -> Skin {
    let tone = |text, fill| Tone {
        text,
        fill,
        edge: gpui::transparent_black(),
    };
    Skin {
        tones: Tones {
            rest: tone(text, fill),
            hovered: tone(lit, palette.fg(0.08)),
        },
        radius: 5.0,
        has_border: false,
        fades: FADES,
    }
}

impl RoutineForm {
    pub(super) fn told(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const RADIUS: f32 = 8.0;
        let is_underway = matches!(self.enhanced, Enhanced::Underway);
        let left = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .children(self.wand(palette, window, cx))
            .children(self.undo(palette, window, cx))
            .children(match self.enhanced {
                Enhanced::Says(what) => Some(says(what, palette)),
                _ => None,
            });
        let foot = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .py(px(6.0))
            .px(px(8.0))
            .border_t_1()
            .border_color(edge(palette))
            .child(left)
            .children(self.mode_button(palette, window, cx));
        div()
            .relative()
            .mb(px(18.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(edge(palette))
            .bg(surface(palette))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let pressed = &event.keystroke;
                if pressed.modifiers.secondary(cx) && pressed.key.eq_ignore_ascii_case("i") {
                    cx.stop_propagation();
                    this.enhance(window, cx);
                }
            }))
            // A browser leaves room under such a field, as under a letter.
            .child(div().pb(px(6.0)).child(self.instructions.clone()))
            .child(foot)
            .children(is_underway.then(|| trace(RADIUS, palette.fg(0.55))))
    }

    fn wand(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.state.read(cx).lineup().features.prompt_enhancer {
            return None;
        }
        let has_text = !self.instructions.read(cx).text(cx).trim().is_empty();
        let is_busy = matches!(self.enhanced, Enhanced::Underway);
        let none = palette.fg(0.08).opacity(0.0);
        let (title, skin) = if is_busy {
            let blue: Hsla = gpui::rgb(BUSY).into();
            let [text, fill] = [blue.opacity(0.95), blue.opacity(0.10)];
            ("Enhancing…", small(text, text, fill, palette))
        } else if has_text {
            let text = palette.high();
            ("Enhance prompt (Ctrl+I)", small(text, text, none, palette))
        } else {
            let text = palette.dim();
            ("Type a prompt to enhance", small(text, text, none, palette))
        };
        let button = button("Enhance prompt", skin, has_text && !is_busy, window, cx)
            .size(px(22.0))
            .child(icon(Icon::Wand, 12.0).stroke(1.75))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.enhance(window, cx)));
        Some(titled(button, title))
    }

    fn undo(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        const NAME: &str = "Undo enhance";
        let is_there = matches!(self.enhanced, Enhanced::Instead(_));
        is_there.then(|| {
            let none = palette.fg(0.08).opacity(0.0);
            let skin = small(palette.med(), palette.high(), none, palette);
            let button = button(NAME, skin, true, window, cx)
                .size(px(22.0))
                .child(icon(Icon::Undo, 11.0).stroke(1.8))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Enhanced::Instead(text) = std::mem::take(&mut this.enhanced) {
                        this.write(text, window, cx);
                    }
                }));
            titled(button, NAME)
        })
    }

    fn write(&self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.instructions
            .update(cx, |field, cx| field.write(text, window, cx));
        cx.notify();
    }

    /// Has an agent write the instructions better: Fleet, or one of the user's
    /// sessions while Fleet has none.
    fn enhance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let text = self.instructions.read(cx).text(cx).trim().to_owned();
        let is_busy = matches!(self.enhanced, Enhanced::Underway);
        if !state.lineup().features.prompt_enhancer || text.is_empty() || is_busy {
            return;
        }
        let fleet = state.list().fleet.as_deref().map(str::to_owned);
        let session = fleet.or_else(|| {
            let sessions = super::sessions(state);
            let mut sessions = sessions.into_iter();
            sessions
                .find(|session| !is_terminal_linked(session))
                .map(|session| session.id.clone())
        });
        let Some(session) = session else {
            return self.say(Enhanced::Says("No session available for AI rewrite"), cx);
        };
        let chat = state.chats().open(&session);
        let written = chat.enhance(&text);
        self.enhanced = Enhanced::Underway;
        self.forgets_enhanced = Task::ready(());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            // It has to be open for as long.
            drop(chat);
            let _ = this.update_in(cx, |this, window, cx| {
                let is_same = this.instructions.read(cx).text(cx).trim() == text;
                let enhanced = match written {
                    // What the user wrote meanwhile would be lost.
                    Ok(_) if !is_same => Enhanced::Says("Text changed, try again"),
                    Ok(better) => match enhanced_text(&better, &text) {
                        Some(better) => {
                            this.write(better.to_owned(), window, cx);
                            Enhanced::Instead(text)
                        }
                        None => Enhanced::Says("Looks good as is"),
                    },
                    Err(EnhanceError::TimedOut) => Enhanced::Says("Enhance timed out"),
                    Err(_) => Enhanced::Says("Enhance unavailable, try again"),
                };
                this.say(enhanced, cx);
            });
        })
        .detach();
    }

    /// Shows what became of the enhancing for a while.
    fn say(&mut self, enhanced: Enhanced, cx: &mut Context<Self>) {
        self.enhanced = enhanced;
        self.forgets_enhanced = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAYS).await;
            let _ = this.update(cx, |this, cx| {
                this.enhanced = Enhanced::No;
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The button of the modes, for an agent that has some.
    fn mode_button(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let agents = &self.state.read(cx).lineup().agents;
        let all = modes::permission_of(agents, &self.routine.provider).modes();
        let mode = modes::current(&all, &self.routine.permission_mode)?.clone();
        let text = if modes::is_loud(&mode.id) {
            gpui::rgb(super::modes::LOUD).into()
        } else {
            palette.low()
        };
        let lit = palette.fg(0.05);
        let is_open = self.modes.is_some();
        let tone = |fill| Tone {
            text,
            fill,
            edge: gpui::transparent_black(),
        };
        let skin = Skin {
            tones: Tones {
                rest: tone(if is_open { lit } else { lit.opacity(0.0) }),
                hovered: tone(lit),
            },
            radius: 5.0,
            has_border: false,
            fades: FADES,
        };
        let at = self.mode_at.clone();
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ());
        let title = SharedString::from(format!("Permission mode: {}", mode.label));
        let words = div()
            .flex()
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label(mode.label).spacing(0.005));
        let button = button("mode", skin, true, window, cx)
            .aria_label(title.clone())
            .aria_expanded(is_open)
            .py(px(3.0))
            .px(px(7.0))
            .child(places.absolute().inset_0())
            .child(high(18.0, words, palette))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.turn_modes(window, cx)));
        Some(titled(button, title))
    }
}

/// What became of the enhancing.
fn says(what: &'static str, palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .ml(px(4.0))
        .text_size(px(10.5))
        .text_color(palette.ghost())
        .child(icon(Icon::Sparkles, 9.0).stroke(1.6))
        .child(label(what))
}
