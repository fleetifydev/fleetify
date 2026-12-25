//! What a button says of itself when the pointer rests on it. The React UI
//! leaves it to the browser (`title`), which draws the system's.

use std::time::{Duration, Instant};

use gpui::{
    div, font, prelude::*, px, relative, App, Context, Div, Global, Pixels, Point, SharedString,
    Stateful, TextRun, Window,
};

use crate::assets::FAMILY;
use crate::theme::{hsla, palette};
use crate::ui::text::{lettered, paragraph};

/// How many lines one shows of the start and of the end of a long text, such as
/// what a program printed before it ended, and how many letters of a line.
const FIRST_LINES: usize = 5;
const LAST_LINES: usize = 10;
const MOST_LETTERS: usize = 240;
const SIZE: f32 = 11.5;
const WIDEST: f32 = 460.0;
/// How long the pointer rests on an element before GPUI shows its tooltip.
const RESTS: Duration = Duration::from_millis(500);

/// When and where the pointer was last pressed.
struct Pressed(Instant, Point<Pixels>);

impl Global for Pressed {}

/// Notes that the pointer was pressed. A tooltip that was about to come then
/// stays away until the pointer moves on, as a browser's does: GPUI would show
/// it over the menu that the press opened.
pub fn pressed(at: Point<Pixels>, cx: &mut App) {
    cx.set_global(Pressed(Instant::now(), at));
}

/// The lines of what it says.
struct Tooltip(Vec<SharedString>);

/// Gives an element a tooltip.
pub fn titled(element: Stateful<Div>, title: impl Into<SharedString>) -> Stateful<Div> {
    let title = title.into();
    titled_by(element, move |_| title.clone())
}

/// Gives an element a tooltip whose words may have changed by the time it shows.
pub fn titled_by(
    element: Stateful<Div>,
    title: impl Fn(&App) -> SharedString + 'static,
) -> Stateful<Div> {
    element.tooltip(move |window, cx| {
        let at = window.mouse_position();
        let pressed = cx.try_global::<Pressed>();
        let is_late =
            pressed.is_some_and(|Pressed(when, there)| when.elapsed() < RESTS || at == *there);
        let lines = if is_late {
            Vec::new()
        } else {
            lines(&title(cx))
        };
        cx.new(|_| Tooltip(lines)).into()
    })
}

/// Leaves out what is in the middle of a text that is too long: what went wrong
/// stands at its start, and what led to it at its end.
fn lines(text: &str) -> Vec<SharedString> {
    let mut lines: Vec<_> = text.trim_end().lines().map(shortened).collect();
    // One in the middle isn't worth a line that says it is missing.
    if lines.len() > FIRST_LINES + LAST_LINES + 1 {
        let last = lines.len() - LAST_LINES;
        lines.splice(FIRST_LINES..last, ["…".into()]);
    }
    lines
}

fn shortened(line: &str) -> SharedString {
    let line = line.replace('\t', "    ");
    match line.char_indices().nth(MOST_LETTERS) {
        Some((end, _)) => format!("{}…", &line[..end]).into(),
        None => line.into(),
    }
}

/// How wide the text of a tooltip is, which GPUI lets be as wide as it wants.
fn width(lines: &[SharedString], window: &Window) -> Pixels {
    let widths = lines.iter().map(|line| {
        let run = TextRun {
            len: line.len(),
            font: font(FAMILY),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = window.text_system();
        text.shape_line(line.clone(), px(SIZE), &[run], None).width
    });
    widths.fold(px(0.0), Pixels::max).min(px(WIDEST))
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.0.is_empty() {
            return div();
        }
        let palette = palette(window, cx);
        let width = width(&self.0, window);
        let lines = self.0.iter().cloned();
        lettered(div(), palette)
            .flex()
            .flex_col()
            .justify_center()
            .min_h(px(24.0))
            .py(px(3.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(hsla(palette.theme.color.surface.popover))
            .border_1()
            .border_color(palette.fg(0.12))
            .text_size(px(SIZE))
            .line_height(relative(1.4))
            .text_color(palette.med())
            .children(lines.map(|line| paragraph(line).within(width)))
    }
}
