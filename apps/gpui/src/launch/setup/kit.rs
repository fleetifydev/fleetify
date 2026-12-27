//! The parts that the widgets of the set-up share.

use std::time::Duration;

use fleetify_viewmodel::first_setup::{Mark, Stand};
use gpui::{
    canvas, div, point, prelude::*, px, relative, size, AnyElement, App, Bounds, BoxShadow,
    ContentMask, Context, Div, Entity, FontWeight, Hsla, Pixels, SharedString, Stateful, Window,
};
use gpui_base::input::InputState;

use crate::assets::Icon;
use crate::theme::{cast, hsla, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::label;

/// How wide what the chat says and asks is.
pub const ROOM: f32 = 640.0 - 2.0 * 28.0;
/// How round the panels are.
const RADIUS: f32 = 10.0;
/// The error of a row, and of the GitHub sign-in.
pub const RED: u32 = 0xf8_71_71;
const GOOD: u32 = 0x43_c9_7f;
const AMBER: u32 = 0xf5_9e_0b;
const QUICK: Duration = Duration::from_millis(120);

/// White at `alpha`: the panels' edges and grounds are the same in both themes.
pub fn white(alpha: f32) -> Hsla {
    gpui::white().opacity(alpha)
}

/// The fill and the text of the set-up's main buttons.
pub fn lit(palette: Palette) -> [Hsla; 2] {
    let button = &palette.theme.color.button;
    [hsla(button.onboarding), hsla(button.on_onboarding)]
}

/// The same while a button can't be pressed.
pub fn unlit(palette: Palette) -> [Hsla; 2] {
    let color = &palette.theme.color;
    [
        hsla(color.surface.secondary),
        hsla(color.text.page_tertiary),
    ]
}

/// How large a button is.
#[derive(Clone, Copy)]
pub struct Shape {
    pub height: f32,
    pub x: f32,
    pub radius: f32,
    pub gap: f32,
    pub size: f32,
}

/// A button in the colours `[fill, text]`.
pub fn solid(
    name: impl Into<SharedString>,
    shape: Shape,
    [fill, text]: [Hsla; 2],
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = name.into();
    let button = pressable(gpui::ElementId::Name(name.clone()), name.clone());
    ringed(button, name, shape.radius, window, cx)
        .flex_none()
        .justify_center()
        .gap(px(shape.gap))
        .h(px(shape.height))
        .px(px(shape.x))
        .rounded(px(shape.radius))
        .text_size(px(shape.size))
        .line_height(relative(1.5))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(fill)
        .text_color(text)
}

/// "Continue →"
pub fn go_on(
    shape: Shape,
    arrow: f32,
    colors: [Hsla; 2],
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    solid("Continue", shape, colors, window, cx)
        .child(label("Continue"))
        .child(icon(Icon::ArrowRight, arrow).stroke(2.4))
}

/// What the user can do about a row.
pub fn action(
    says: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    const SHAPE: Shape = Shape {
        height: 22.0,
        x: 9.0,
        radius: 5.0,
        gap: 4.0,
        size: 11.0,
    };
    let [fill, text] = lit(palette);
    window.with_id(says, |window| {
        let hover = Hover::of("hover", window, cx);
        let shown = if hover.is_on(cx) { 0.88 } else { 1.0 };
        let fill = faded("fill", fill.opacity(shown), QUICK, window, cx);
        solid(says, SHAPE, [fill, text], window, cx)
            .on_hover(hover.listen())
            .child(label(says))
    })
}

/// Words with a line around them.
pub fn quiet(
    name: &'static str,
    [height, x, size]: [f32; 3],
    edge: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let text = hsla(palette.theme.color.text.page_secondary);
    ringed(pressable(name, name), name, 5.0, window, cx)
        .flex_none()
        .gap(px(5.0))
        .h(px(height))
        .px(px(x))
        .rounded(px(5.0))
        .border_1()
        .border_color(white(edge))
        .text_size(px(size))
        .line_height(relative(1.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .child(label(name))
}

/// Words to press, underlined.
pub fn words(
    says: impl Into<SharedString>,
    size: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let says = says.into();
    let color = hsla(palette.theme.color.text.page_secondary);
    let key = gpui::ElementId::Name(says.clone());
    let line = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(2.0))
        .h(px(1.0))
        .bg(color);
    ringed(pressable(key, says.clone()), says.clone(), 2.0, window, cx)
        .flex_none()
        .gap(px(5.0))
        .text_size(px(size))
        .line_height(relative(1.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(div().relative().child(label(says)).child(line))
}

/// The box around a widget.
pub fn panel() -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(white(0.08))
        .bg(white(0.02))
        .overflow_hidden()
        .shadow(vec![BoxShadow {
            inset: true,
            ..cast(white(0.025), [0.0, 1.0], 0.0, 0.0)
        }])
}

/// `panel` in its place under the text, over its shadow. GPUI paints one under
/// all of a box, where it would show through this one.
pub fn placed(panel: Div) -> Div {
    let shadow = canvas(
        |_, _, _| (),
        |bounds, (), window, _| {
            let shadow = cast(gpui::black().opacity(0.28), [0.0, 6.0], 20.0, 0.0);
            for bounds_beside in beside(bounds) {
                let mask = ContentMask {
                    bounds: bounds_beside,
                };
                window.with_content_mask(Some(mask), |window| {
                    window.paint_drop_shadows(
                        bounds,
                        px(RADIUS).into(),
                        std::slice::from_ref(&shadow),
                    );
                });
            }
        },
    );
    div()
        .relative()
        .mt(px(12.0))
        .child(shadow.absolute().inset_0())
        .child(panel)
}

/// What lies around a panel, in strips: above and below it, beside it, and
/// beside each line of its round corners.
fn beside(panel: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    /// As far as its shadow goes.
    const REACH: f32 = 40.0;
    /// How far in each line of a corner begins, from the outermost.
    const CORNER: [f32; 7] = [7.0, 5.0, 3.0, 2.0, 2.0, 1.0, 1.0];
    let around = panel.extend(gpui::Edges::all(px(REACH)));
    let strip = |left: Pixels, top: Pixels, right: Pixels, bottom: Pixels| {
        Bounds::new(point(left, top), size(right - left, bottom - top))
    };
    let mut strips = vec![
        strip(around.left(), around.top(), around.right(), panel.top()),
        strip(
            around.left(),
            panel.bottom(),
            around.right(),
            around.bottom(),
        ),
        strip(around.left(), panel.top(), panel.left(), panel.bottom()),
        strip(panel.right(), panel.top(), around.right(), panel.bottom()),
    ];
    let line = px(1.0);
    let (mut upper, mut lower) = (panel.top(), panel.bottom() - line);
    for in_by in CORNER.map(px) {
        for top in [upper, lower] {
            let bottom = top + line;
            strips.push(strip(panel.left(), top, panel.left() + in_by, bottom));
            strips.push(strip(panel.right() - in_by, top, panel.right(), bottom));
        }
        upper += line;
        lower -= line;
    }
    strips
}

/// How a row stands, with its mark before it.
pub fn pill(stand: &Stand, palette: Palette) -> Div {
    let text = &palette.theme.color.text;
    let (dim, color) = (hsla(text.page_tertiary), hsla(text.page_secondary));
    let dot = |across: f32, color: Hsla| {
        div()
            .flex_none()
            .size(px(across))
            .rounded_full()
            .bg(color)
            .into_any_element()
    };
    let mark: AnyElement = match stand.mark {
        Mark::Pending => dot(5.0, dim),
        Mark::Running => loader(10.0, dim).into_any_element(),
        Mark::Good => div()
            .text_color(gpui::rgb(GOOD))
            .child(icon(Icon::Check, 15.0).stroke(2.5))
            .into_any_element(),
        Mark::Open => dot(6.0, Hsla::from(gpui::rgb(AMBER)).opacity(0.92)),
        Mark::Bad => div()
            .text_color(Hsla::from(gpui::rgb(RED)).opacity(0.92))
            .child(icon(Icon::X, 10.0).stroke(2.8))
            .into_any_element(),
    };
    let color = match stand.mark {
        Mark::Pending | Mark::Running => dim,
        _ => color,
    };
    // The check says it.
    let says = (stand.mark != Mark::Good).then(|| label(stand.says.clone()));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .text_size(px(11.0))
        .line_height(relative(1.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(mark)
        .children(says)
}

/// The box of a field under a row.
pub fn field_box<V: 'static>(
    field: &Entity<InputState>,
    palette: Palette,
    cx: &mut Context<V>,
) -> Div {
    let hint = palette.high().opacity(0.5);
    div()
        .flex()
        .flex_col()
        .justify_center()
        .flex_1()
        .min_w_0()
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(white(0.10))
        .bg(gpui::black().opacity(0.25))
        .text_size(px(12.0))
        .line_height(relative(1.5))
        .text_color(palette.high())
        .cursor_text()
        .child(field::hinted(field, hint, palette, cx))
}
