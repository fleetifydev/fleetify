//! The small parts of the control centre: its signs, its keys and its colours.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::control::{Errand, Setting, Sign, Tone};
use fleetify_viewmodel::fleet::layout::NodeState;
use gpui::{
    div, prelude::*, px, relative, svg, Animation, AnimationExt as _, AnyElement, App, Div,
    FontWeight, Hsla,
};

use super::super::overlay::mark;
use super::super::{colored, AMBER, RED};
use crate::assets::{system_ui, Icon};
use crate::theme::{curve, hsla, Palette};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::mark::spinner;
use crate::ui::text::label;

/// How long the dot of what waits takes to fade and come back.
const WAITS: Duration = Duration::from_millis(2200);

pub fn error(palette: Palette) -> Hsla {
    hsla(palette.theme.color.error.text)
}

/// The colour of what calls for the user.
pub fn alarm(tone: Tone, palette: Palette) -> Option<Hsla> {
    match tone {
        Tone::Warning => Some(colored(AMBER)),
        Tone::Bad => Some(error(palette)),
        Tone::Plain | Tone::Active => None,
    }
}

/// How an agent stands, as the sidebar has it: a ring with what is in it
/// (`AgentStatusIcon`), in a box of `across` px.
pub fn state_sign(state: NodeState, across: f32, palette: Palette, cx: &App) -> AnyElement {
    let ring = |color: Hsla, opacity: f32, more: &str| {
        let data = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6.65" stroke="#000" stroke-width="1.7" stroke-opacity="{opacity}"/>{more}</svg>"##
        );
        svg().data(data.as_bytes()).size_full().text_color(color)
    };
    let within = px((across - 2.0).max(10.0));
    let sign = match state {
        NodeState::Working => spinner(within.into(), 1.7, palette.med()).into_any_element(),
        NodeState::Done => ring(palette.dim(), 0.42, "").into_any_element(),
        NodeState::Failed => {
            const CROSS: &str = r##"<path d="M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5" stroke="#000" stroke-width="1.7" stroke-linecap="round"/>"##;
            ring(colored(RED), 1.0, CROSS).into_any_element()
        }
        NodeState::Needs => {
            const DOT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="2.7" fill="#000"/></svg>"##;
            let amber = colored(AMBER);
            let dot = svg().data(DOT).absolute().inset_0().size_full();
            let dot = dot.text_color(amber);
            let dot = if cx.reduce_motion() {
                dot.into_any_element()
            } else {
                let waits = Animation::new(WAITS).repeat().with_max_fps(20.0);
                let along = curve(easing::EASE_IN_OUT);
                dot.with_animation("waits", waits, move |dot, time| {
                    let there = 1.0 - (2.0 * time - 1.0).abs();
                    dot.opacity(1.0 - 0.6 * along(there))
                })
                .into_any_element()
            };
            let ring = ring(amber, 1.0, "");
            div().size_full().child(ring).child(dot).into_any_element()
        }
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(across))
        .child(div().relative().flex_none().size(within).child(sign))
        .into_any_element()
}

/// Where a sign stands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Row,
    /// Over the details of a row.
    Head,
    /// Over its figures, where a logo is as large as in the row.
    Report,
}

pub fn sign(sign: &Sign, place: Place, palette: Palette, cx: &App) -> AnyElement {
    let of = |row: f32, head: f32| if place == Place::Row { row } else { head };
    let logo_of = |row: f32, head: f32| if place == Place::Head { head } else { row };
    let which = match sign {
        Sign::State(state) => return state_sign(*state, of(12.0, 13.0), palette, cx),
        Sign::Tool(tool) => return logo(tool.clone(), logo_of(13.0, 14.0)).into_any_element(),
        Sign::Fleet => {
            let color = of_place(place, palette);
            return mark(logo_of(12.0, 14.0), color).into_any_element();
        }
        Sign::Command => return icon(Icon::CornerDownLeft, of(11.0, 13.0)).into_any_element(),
        Sign::Errand(errand) => match errand {
            Errand::New => Icon::Plus,
            Errand::Message => Icon::MessageSquare,
            Errand::Stop => Icon::Square,
            Errand::Archive => Icon::Archive,
            Errand::Fit => Icon::Maximize,
        },
        Sign::Setting(setting) => match setting {
            Setting::Mode | Setting::Model => Icon::Sparkles,
            Setting::Camera => Icon::Crosshair,
            Setting::Rules => Icon::FileText,
            Setting::Effort => Icon::Gauge,
        },
        Sign::Settings => Icon::Settings2,
        Sign::Project => Icon::FolderGit,
        Sign::Model => Icon::Sparkles,
        Sign::Server => Icon::Plug,
        Sign::Key => Icon::CircleDot,
    };
    icon(which, 13.0).into_any_element()
}

fn of_place(place: Place, palette: Palette) -> Hsla {
    if place == Place::Row {
        palette.dim()
    } else {
        palette.high()
    }
}

/// A key as this system has it.
pub fn named(key: &str) -> String {
    if cfg!(target_os = "macos") {
        key.to_owned()
    } else {
        key.replace('⌘', "Ctrl+")
    }
}

/// A key to press (`.fr-kbd`). The page's own font has no signs of keys but
/// the arrows up and down, so the others are the system's.
pub fn key_chip(key: &str, palette: Palette, cx: &App) -> Div {
    let key = named(key);
    let is_sign = |c: char| !c.is_ascii() && !matches!(c, '↑' | '↓' | '−' | '–');
    let (words, signs) = match key.find(is_sign) {
        Some(at) => key.split_at(at),
        None => (&*key, ""),
    };
    let signs = (!signs.is_empty()).then(|| {
        div()
            .font_family(system_ui(cx))
            .when(!words.is_empty(), |signs| signs.ml(px(2.0)))
            .child(label(signs.to_owned()))
    });
    let words = (!words.is_empty()).then(|| label(words.to_owned()));
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(16.0))
        .h(px(16.0))
        .px(px(4.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.strong))
        .text_size(px(10.0))
        .line_height(relative(1.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.dim())
        .children(words)
        .children(signs)
}
