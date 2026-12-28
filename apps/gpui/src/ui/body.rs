//! A field of several lines, which its corner makes higher or lower.

use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, Context, CursorStyle, Div,
    DragMoveEvent, Empty, Entity, EntityId, EventEmitter, FocusHandle, Focusable, Hsla,
    MouseButton, Pixels, SharedString, Window,
};
use gpui_base::input::{InputEditorStyle, InputEvent, TextareaState};

use crate::theme::{palette, Palette};
use crate::ui::field::{area, show_area};
use crate::ui::strut;
use crate::ui::text::paragraph;

/// How a field looks, and how high it is.
#[derive(Clone, Copy)]
pub struct Look {
    /// What it is in, which also gives its words their size.
    pub frame: fn(Palette, &App) -> Div,
    /// What shows while nothing is written in it.
    pub hint: Option<&'static str>,
    /// How many lines it has room for at first, and how high one is.
    pub lines: u8,
    pub line: f32,
    /// How high its lines are together at least.
    pub least: f32,
}

/// The corner of this field, while it is dragged.
struct Corner(EntityId);

/// What was written changed.
pub struct Written;

pub struct BodyField {
    area: Entity<TextareaState>,
    look: Look,
    hint: Option<SharedString>,
    /// The colour of the hint.
    hinted: fn(Palette) -> Hsla,
    /// How high the text's part of it is.
    height: f32,
    /// Where the pointer was the last time while the corner is dragged.
    at: Pixels,
}

impl EventEmitter<Written> for BodyField {}

impl BodyField {
    pub fn new(look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let area = cx.new(|cx| area(window, cx).rows(1));
        cx.subscribe(&area, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.emit(Written);
            }
        })
        .detach();
        Self {
            area,
            height: look.line * f32::from(look.lines),
            hint: look.hint.map(SharedString::new_static),
            hinted: |palette| palette.dim(),
            look,
            at: px(0.0),
        }
    }

    pub fn text(&self, cx: &App) -> String {
        self.area.read(cx).value().to_string()
    }

    /// Has the hint in another colour.
    pub fn hinted(mut self, color: fn(Palette) -> Hsla) -> Self {
        self.hinted = color;
        self
    }

    /// What the text is in, for who hears its keys.
    pub fn area(&self) -> &Entity<TextareaState> {
        &self.area
    }

    /// Asks for something else while nothing is written.
    pub fn ask(&mut self, hint: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.hint = Some(hint.into());
        cx.notify();
    }

    pub fn write(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.area
            .update(cx, |area, cx| area.set_value(text, window, cx));
        cx.emit(Written);
    }

    fn resize(&mut self, event: &DragMoveEvent<Corner>, _: &mut Window, cx: &mut Context<Self>) {
        // Every field on screen hears of it.
        if event.drag(cx).0 != cx.entity_id() {
            return;
        }
        let now = event.event.position.y;
        let more = f32::from(now - std::mem::replace(&mut self.at, now));
        self.height = (self.height + more).max(self.look.least);
        cx.notify();
    }
}

/// The two lines that a browser draws in the corner, each with a dark one
/// beside it.
fn grip() -> impl IntoElement {
    /// How far each starts from the right, and how long it is.
    const LINES: [(f32, u8); 2] = [(8.0, 6), (4.0, 2)];
    const DOT: Pixels = px(1.0);
    canvas(
        |_, _, _| (),
        |bounds: Bounds<Pixels>, (), window, _| {
            let end = bounds.bottom_right();
            let mut dot = |from: f32, nth: u8, color: Hsla| {
                let up = f32::from(nth);
                let at = end + point(px(up - from), px(-3.0 - up));
                window.paint_quad(fill(Bounds::new(at, size(DOT, DOT)), color.opacity(0.6)));
            };
            for (from, long) in LINES {
                (0..=long).for_each(|nth| dot(from + 1.0, nth, gpui::black()));
                (0..long).for_each(|nth| dot(from, nth, gpui::white()));
            }
        },
    )
    .size_full()
}

impl Focusable for BodyField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.area.focus_handle(cx)
    }
}

impl Render for BodyField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const CORNER: f32 = 15.0;
        let palette = palette(window, cx);
        self.area.update(cx, |area, _| {
            area.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                muted_foreground: palette.high().opacity(0.5),
                caret: palette.high(),
                selection: palette.fg(0.2),
                ..InputEditorStyle::default()
            });
        });
        let corner = div()
            .id("corner")
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(CORNER))
            .cursor(CursorStyle::ResizeUpDown)
            .child(grip())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, _| {
                    this.at = event.position.y;
                    // The keyboard stays where it is.
                    window.prevent_default();
                }),
            )
            .on_drag(Corner(cx.entity_id()), |_, _, _, cx| cx.new(|_| Empty));
        let area = self.area.clone();
        let hint = self.hint.clone();
        let hint = hint.filter(|_| area.read(cx).value().is_empty());
        let hint = hint.map(|hint| {
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .text_color((self.hinted)(palette))
                .child(paragraph(hint))
        });
        (self.look.frame)(palette, cx)
            .relative()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The room around the words is the field's too.
                if !window.default_prevented() {
                    area.update(cx, |area, cx| area.focus(window, cx));
                }
            })
            .on_drag_move(cx.listener(Self::resize))
            .child(
                div()
                    .flex()
                    // Seven lines end on half a pixel.
                    .child(strut(self.height, palette.scale))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .children(hint)
                            .child(show_area(&self.area).absolute().size_full()),
                    ),
            )
            .child(corner)
    }
}
