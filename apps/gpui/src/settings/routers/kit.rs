//! What the cards of this page are made of.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Div, FontWeight, Hsla, Role, SharedString,
    Stateful, Toggled, Window,
};

use crate::settings::parts::{filled, line};
use crate::settings::providers::kit::prose;
use crate::theme::{cast, hsla, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::logo::logo;
use crate::ui::text::label;

pub const FADES: Duration = Duration::from_millis(120);
/// What is said of something that went wrong here.
const PINK: u32 = 0xfc_a5_a5;
/// The words on what is white in both themes.
pub const INK: u32 = 0x0d_0d_0d;

/// A card.
pub fn card(palette: Palette) -> Div {
    div()
        .rounded(px(10.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.card))
}

pub fn wrong(text: impl Into<SharedString>) -> Div {
    prose(text, 11.5, gpui::rgb(PINK).into())
}

/// The mark of a service, a square of `size`, in the colour of the text around
/// it where it has none of its own.
pub fn mark(id: &str, name: &str, size: f32, palette: Palette) -> AnyElement {
    let corner = size * 0.24;
    let own = |file: &'static str| logo(file, size);
    let square = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .line_height(relative(1.0));
    match id {
        "builtin" => own("router/builtin").into_any_element(),
        "notdiamond" => own("router/notdiamond").into_any_element(),
        "openrouter" => own("router/openrouter").into_any_element(),
        "vercel" => own("router/vercel").into_any_element(),
        "requesty" => own("router/requesty").into_any_element(),
        "portkey" => own("router/portkey").into_any_element(),
        "cloudflare" => own("cloudflare-workers-ai").into_any_element(),
        "weave" => own("router/weave").rounded(corner).into_any_element(),
        "litellm" => square
            .text_size(px((size * 0.8).round()))
            .child(label("🚅"))
            .into_any_element(),
        // One without a mark: its initial.
        _ => {
            let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
            square
                .rounded(px(corner))
                .bg(line(palette))
                .text_color(palette.low())
                .text_size(px((size * 0.5).round()))
                .font_weight(FontWeight::BOLD)
                .child(label(initial))
                .into_any_element()
        }
    }
}

/// How the choices in a row look.
#[derive(Clone, Copy)]
pub struct Looks {
    /// Of the row's corners, and of a choice's.
    pub radii: [f32; 2],
    pub x: f32,
    pub size: f32,
    pub spacing: f32,
}

/// One to pick.
pub struct Choice {
    pub id: SharedString,
    pub name: SharedString,
    pub mark: Option<AnyElement>,
    pub is_picked: bool,
    pub is_enabled: bool,
}

/// Choices in a row, which goes on under itself where there is no room. The
/// one that is picked is white, in both themes.
pub fn choices(
    name: &'static str,
    looks: Looks,
    all: Vec<Choice>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
) -> Div {
    let pick = Rc::new(pick);
    let shown: Vec<_> = all
        .into_iter()
        .map(|choice| {
            window.with_id(choice.id.clone(), |window| {
                shown(name, choice, looks, pick.clone(), palette, window, cx)
            })
        })
        .collect();
    let row = div()
        .id(name)
        .role(Role::RadioGroup)
        .aria_label(name)
        .flex()
        .flex_wrap()
        .min_w_0()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(looks.radii[0]))
        .border_1()
        .border_color(line(palette))
        .bg(filled(palette))
        .children(shown);
    div().flex().child(row)
}

fn shown(
    group: &'static str,
    choice: Choice,
    looks: Looks,
    pick: Rc<impl Fn(&SharedString, &mut Window, &mut App) + 'static>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let Choice {
        id,
        name,
        mark,
        is_picked,
        is_enabled,
    } = choice;
    let (text, fill): (Hsla, Hsla) = if is_picked {
        (gpui::rgb(INK).into(), gpui::white())
    } else {
        (palette.low(), gpui::white().opacity(0.0))
    };
    let text = faded("text", text, FADES, window, cx);
    let fill = faded("fill", fill, FADES, window, cx);
    let key = SharedString::from(format!("{group}/{id}"));
    let shadow = cast(gpui::black().opacity(0.15), [0.0, 1.0], 2.0, 0.0);
    ringed(
        pressable(key.clone(), name.clone()),
        key,
        looks.radii[1],
        window,
        cx,
    )
    .role(Role::RadioButton)
    .aria_toggled(if is_picked {
        Toggled::True
    } else {
        Toggled::False
    })
    .flex_none()
    .gap(px(7.0))
    .py(px(5.0))
    .px(px(looks.x))
    .rounded(px(looks.radii[1]))
    .bg(fill)
    .text_size(px(looks.size))
    .font_weight(FontWeight::SEMIBOLD)
    .text_color(text)
    .when(is_picked, |shown| shown.shadow(vec![shadow]))
    .when(!is_enabled && !is_picked, |shown| shown.opacity(0.6))
    .when(!is_enabled || is_picked, |shown| shown.cursor_default())
    .children(mark)
    .child(label(name).spacing(looks.spacing))
    .when(is_enabled && !is_picked, |shown| {
        shown.on_click(move |_, window, cx| pick(&id, window, cx))
    })
}
