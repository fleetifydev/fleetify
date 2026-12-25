//! The field: its size, its keys, what it says while it is empty, and the
//! files mentioned in it.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::mentions::Mentions;
use gpui::{
    canvas, div, fill, point, prelude::*, px, rgba, size, Animation, AnimationExt as _, AnyElement,
    App, Bounds, Context, Div, Entity, Focusable as _, Font, Hsla, LineFragment, Pixels, Window,
};
use gpui_base::input::{
    Enter, Escape, IndentInline, InputEditorStyle, MoveDown, MoveUp, OutdentInline, Paste,
    Textarea, TextareaState,
};

use super::{tall, Composer, Enhance};
use crate::theme::{curve, Palette};
use crate::ui::field::{area, FREE};
use crate::ui::text::label;

/// The text's size and the height of its lines. GPUI's text area has whole
/// pixels for them: today's are 21.7.
const SIZE: f32 = 14.0;
const LINE: f32 = 22.0;
/// What is over and under the text, and beside it.
const PAD: f32 = 5.0;
const BESIDE: f32 = 4.0;
/// Its height with one line, and at the most.
const LOWEST: f32 = 31.7;
const HIGHEST: f32 = 200.0;
/// How many lines are whole in that.
const MOST_LINES: usize = 8;
/// What the row holds besides the field.
const REST: f32 = 152.0;
/// The same under the map, where the other buttons are in a row of their own.
const REST_ON_MAP: f32 = 92.0;
/// How long the empty field's words take to come in.
const COMES: Duration = Duration::from_millis(420);

pub(super) fn new(window: &mut Window, cx: &mut Context<Composer>) -> Entity<TextareaState> {
    cx.new(|cx| {
        area(window, cx)
            .auto_grow(1, MOST_LINES)
            .submit_on_enter(true)
    })
}

/// How many lines `text` takes, or more than fit.
fn lines(text: &str, width: Pixels, font: Font, window: &Window) -> usize {
    let mut wrapper = window.text_system().line_wrapper(font, px(SIZE));
    let mut lines = 0;
    for line in text.split('\n') {
        let line = [LineFragment::text(line)];
        lines += 1 + wrapper
            .wrap_line(&line, width, Default::default())
            .take(MOST_LINES + 1)
            .count();
        if lines > MOST_LINES {
            break;
        }
    }
    lines
}

/// Where `range` of the field's text is: a part for each line it is on.
fn parts(field: &TextareaState, range: std::ops::Range<usize>) -> Vec<Bounds<Pixels>> {
    let text = field.text().slice(range.clone()).to_string();
    let mut parts: Vec<Bounds<Pixels>> = Vec::new();
    for (at, letter) in text.char_indices() {
        let start = range.start + at;
        let Some(place) = field.range_to_bounds(&(start..start + letter.len_utf8())) else {
            continue;
        };
        match parts.last_mut() {
            Some(last) if last.top() == place.top() => *last = last.union(&place),
            // At the end of a line a letter reaches to the start of the next.
            _ if place.size.width > px(0.0) => parts.push(place),
            _ => {}
        }
    }
    parts
}

impl Composer {
    /// Whether the keyboard is in the field, and not in one of the panels, and
    /// the field takes what is typed.
    fn is_typing(&self, window: &Window, cx: &App) -> bool {
        !self.is_locked() && self.field.read(cx).focus_handle(cx).is_focused(window)
    }

    /// The field, which gives `room` to what is after it.
    pub(super) fn field(
        &self,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rest = if self.hub.is_some() {
            REST_ON_MAP
        } else {
            REST
        };
        let width = self.width - rest - room;
        let text_width = width - 2.0 * BESIDE;
        let font = window.text_style().font();
        let height = match lines(&self.text, px(text_width), font, window) {
            1 => LOWEST,
            lines => (lines as f32 * LINE + 2.0 * PAD).min(HIGHEST),
        };
        let locked = self.is_locked();
        self.field.update(cx, |field, cx| {
            field.set_disabled(locked, cx);
            field.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                muted_foreground: palette.ghost(),
                caret: palette.high(),
                selection: palette.fg(0.2),
                ..InputEditorStyle::default()
            });
        });
        let area = div()
            .absolute()
            // GPUI's baseline is a pixel under a browser's.
            .top(px(PAD - 1.0))
            .bottom(px(PAD + 1.0))
            .left(px(BESIDE))
            .w(px(text_width + FREE))
            .text_size(px(SIZE))
            .line_height(px(LINE))
            .text_color(palette.high())
            .child(Textarea::new(&self.field));
        let says = self.text.is_empty() && !self.dragging;
        tall(height, palette)
            .flex_none()
            .w(px(width))
            .ml(px(4.0))
            .mr(px(6.0))
            .children(says.then(|| self.voice(text_width, palette, cx)))
            .children(self.marks(cx))
            .child(area)
            .children(self.enhanced(palette, cx))
    }

    /// What the empty field says.
    fn voice(&self, width: f32, palette: Palette, cx: &Context<Self>) -> AnyElement {
        if let Some(invites) = self.invites(cx) {
            return self.words(width, invites, palette.dim()).into_any_element();
        }
        let coming = Animation::new(COMES).with_easing(curve(easing::GLIDE));
        self.words(width, self.says.1.clone(), palette.dim().opacity(0.8))
            .with_animation(("says", self.spoke), coming, |says, time| {
                says.opacity(time).top(px(PAD + 5.0 * (1.0 - time)))
            })
            .into_any_element()
    }

    fn words(&self, width: f32, says: String, color: Hsla) -> Div {
        div()
            .absolute()
            .top(px(PAD))
            .left(px(BESIDE))
            .w(px(width))
            .flex()
            .text_size(px(SIZE))
            .line_height(gpui::relative(1.55))
            .text_color(color)
            .child(label(says).spacing(-0.006).cut())
    }

    /// A wash behind each file mentioned.
    fn marks(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        if !self.text.contains('@') {
            return None;
        }
        let all = self.known_names(cx);
        let names = Mentions::new(all.iter().map(String::as_str));
        let known = |at: &std::ops::Range<usize>| {
            let name =
                self.text[at.start + 1..at.end].trim_end_matches(['.', ',', '!', '?', ':', ';']);
            all.iter().any(|known| known == name)
        };
        let marked: Vec<_> = names.of(&self.text).into_iter().filter(known).collect();
        let field = self.field.clone();
        let marks = canvas(
            |_, _, _| (),
            move |area, (), window, cx| {
                let field = field.read(cx);
                for range in &marked {
                    for part in parts(field, range.clone()) {
                        let part = Bounds {
                            origin: point(part.origin.x - px(2.0), part.origin.y),
                            size: size(part.size.width + px(4.0), part.size.height),
                        };
                        let part = part.intersect(&area);
                        let wash = fill(part, rgba(0x60_a5_fa_2e)).corner_radii(px(3.0));
                        window.paint_quad(wash);
                    }
                }
            },
        );
        Some(marks.absolute().inset_0())
    }

    /// What the composer's keys do, before the field has them.
    pub(super) fn with_keys(&self, composer: Div, cx: &mut Context<Self>) -> Div {
        composer
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                if !this.is_typing(window, cx) {
                    return;
                }
                if this.pick_here(window, cx) {
                    cx.stop_propagation();
                } else if !enter.shift {
                    cx.stop_propagation();
                    this.submit(window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.is_typing(window, cx) {
                    cx.stop_propagation();
                    if !this.pick_here(window, cx) {
                        window.focus_next(cx);
                    }
                } else if this.has_keyboard(window, cx) {
                    cx.stop_propagation();
                    window.focus_next(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                if this.is_typing(window, cx) {
                    cx.stop_propagation();
                    if !this.pick_here(window, cx) && !this.next_mode(cx) {
                        window.focus_prev(cx);
                    }
                } else if this.has_keyboard(window, cx) {
                    cx.stop_propagation();
                    window.focus_prev(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.is_typing(window, cx)
                    && (this.pick_other(-1, cx) || this.earlier(window, cx))
                {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.is_typing(window, cx) && (this.pick_other(1, cx) || this.later(window, cx))
                {
                    cx.stop_propagation();
                }
            }))
            // From a field Escape never leads out of the chat.
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                this.escape(cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                if this.is_typing(window, cx) && this.paste_images(cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &Enhance, _, cx| this.enhance(cx)))
    }
}
