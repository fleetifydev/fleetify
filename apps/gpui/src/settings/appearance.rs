//! Settings → Theme (`theme/theme-mode-cards.tsx`, `chat/chat-style-picker.tsx`).

use std::time::Duration;

use fleetify_host::ui_state::ThemeMode;
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, Entity, FontWeight, Hsla, Role, SharedString,
    Toggled, Window,
};

use super::parts::{heading, intro, line, strong, strong_line};
use crate::assets::Icon;
use crate::state::{not_here_yet, AppState};
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::rich::Look;
use crate::ui::text::{label, paragraph};

/// `transition: border-color .15s ease, background .15s ease`
const FADES: Duration = Duration::from_millis(150);
/// How wide an intro gets here.
const INTRO: f32 = 540.0;

const MODES: [(ThemeMode, &str); 3] = [
    (ThemeMode::System, "System"),
    (ThemeMode::Dark, "Dark"),
    (ThemeMode::Light, "Light"),
];

/// How a chat reads. Only the second is in this app so far.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChatStyle {
    Reading,
    Clean,
    Focused,
}

const STYLES: [(ChatStyle, &str, &str); 3] = [
    (
        ChatStyle::Reading,
        "Reading",
        "Serif text in a narrow column, each turn's steps in one line",
    ),
    (
        ChatStyle::Clean,
        "Clean",
        "Sans text with every step shown inline",
    ),
    (
        ChatStyle::Focused,
        "Focused",
        "Each turn's work in one \"Worked for…\" card",
    ),
];

pub struct Appearance {
    state: Entity<AppState>,
}

impl Appearance {
    pub fn new(state: Entity<AppState>) -> Self {
        Self { state }
    }

    fn styles(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let cards = STYLES.map(|(style, name, hint)| {
            let on = style == ChatStyle::Clean;
            let (hover, fill, edge) = window.with_id(name, |window| {
                let hover = Hover::of("hover", window, cx);
                let edge = if on {
                    palette.high()
                } else if hover.is_on(cx) {
                    strong_line(palette)
                } else {
                    line(palette)
                };
                let fill = palette.fg(if on { 0.025 } else { 0.0 });
                (
                    hover,
                    faded("fill", fill, FADES, window, cx),
                    faded("edge", edge, FADES, window, cx),
                )
            });
            let state = self.state.clone();
            ringed(pressable(name, name), name, 12.0, window, cx)
                .role(Role::RadioButton)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex_1()
                .min_w_0()
                .flex_col()
                .items_start()
                .gap(px(4.0))
                .pt(px(10.0))
                .px(px(10.0))
                .pb(px(12.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(edge)
                .bg(fill)
                .on_hover(hover.listen())
                .child(style_preview(style, palette))
                .child(
                    div()
                        .flex()
                        .mt(px(6.0))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.high())
                        .child(label(name)),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.5))
                        .line_height(relative(1.45))
                        .text_color(palette.low())
                        .child(paragraph(hint)),
                )
                .on_click(move |_, window, cx| {
                    if !on {
                        not_here_yet(&state, "This chat style", window, cx);
                    }
                })
        });
        div()
            .flex()
            .items_stretch()
            .gap(px(12.0))
            .max_w(px(640.0))
            .children(cards)
    }
}

/// The themes to pick from. `pick` is told of the one that the user picks.
pub fn modes(
    picked: ThemeMode,
    pick: impl Fn(ThemeMode, &mut Window, &mut App) + Clone + 'static,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let cards = MODES.map(|(mode, name)| {
        let on = mode == picked;
        let secondary = hsla(palette.theme.color.surface.secondary);
        let fill = secondary.opacity(if on { 1.0 } else { 0.0 });
        let edge = if on { palette.high() } else { line(palette) };
        let (fill, edge) = window.with_id(name, |window| {
            (
                faded("fill", fill, FADES, window, cx),
                faded("edge", edge, FADES, window, cx),
            )
        });
        let pick = pick.clone();
        ringed(pressable(name, name), name, 12.0, window, cx)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex_1()
            .flex_col()
            .items_stretch()
            .gap(px(8.0))
            .p(px(8.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .child(mode_preview(mode))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .text_size(px(12.5))
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if on { palette.high() } else { palette.med() })
                    .children(on.then(|| icon(Icon::Check, 12.0).stroke(2.6)))
                    .child(label(name)),
            )
            .on_click(move |_, window, cx| {
                pick(mode, window, cx);
            })
    });
    div().flex().gap(px(10.0)).children(cards)
}

/// A line of what a preview shows.
fn bar(height: f32, color: Hsla) -> Div {
    div().flex_none().h(px(height)).rounded(px(3.0)).bg(color)
}

/// The app in small, in a theme's colours.
fn mode_preview(mode: ThemeMode) -> Div {
    let swatch = |is_dark: bool| {
        let (background, ink) = if is_dark {
            (0x16_16_18, gpui::white())
        } else {
            (0xfb_fb_fc, gpui::black())
        };
        let [accent, text, dim] = if is_dark {
            [0.55, 0.82, 0.22]
        } else {
            [0.45, 0.78, 0.16]
        }
        .map(|alpha| ink.opacity(alpha));
        div()
            .flex_1()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(5.0))
            .py(px(12.0))
            .px(px(11.0))
            .bg(gpui::rgb(background))
            .child(bar(5.0, accent).w(px(16.0)))
            .child(bar(5.0, text).w(relative(0.78)))
            .child(bar(4.0, dim).w(relative(0.92)))
            .child(bar(4.0, dim).w(relative(0.58)))
    };
    const RADIUS: f32 = 8.0;
    let swatches = match mode {
        ThemeMode::System => vec![
            swatch(true).rounded_l(px(RADIUS)),
            swatch(false).rounded_r(px(RADIUS)),
        ],
        ThemeMode::Dark => vec![swatch(true).rounded(px(RADIUS))],
        ThemeMode::Light => vec![swatch(false).rounded(px(RADIUS))],
    };
    div()
        .flex()
        .h(px(80.0))
        .rounded(px(RADIUS + 1.0))
        .border_1()
        .border_color(gpui::rgba(0x80_80_80_2e))
        .children(swatches)
}

/// A chat in small, in one of the styles (`.csp-prev`).
fn style_preview(style: ChatStyle, palette: Palette) -> Div {
    let faint = |height: f32, width: f32| bar(height, palette.fg(0.1)).w(relative(width));
    let work = match style {
        ChatStyle::Reading => faint(4.0, 0.46),
        ChatStyle::Clean => div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(faint(3.0, 0.55))
            .child(faint(3.0, 0.40))
            .child(faint(3.0, 0.55)),
        ChatStyle::Focused => div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .py(px(4.0))
            .px(px(6.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .child(bar(6.0, palette.fg(0.16)).w(px(6.0)).rounded(px(2.0)))
            .child(bar(3.0, palette.fg(0.12)).w(relative(0.45))),
    };
    let is_reading = style == ChatStyle::Reading;
    let text = |width: f32| {
        let (height, alpha) = if is_reading { (5.0, 0.22) } else { (4.0, 0.16) };
        bar(height, palette.fg(alpha)).w(relative(width))
    };
    div()
        .w_full()
        .h(px(92.0))
        .py(px(10.0))
        .px(px(if is_reading { 22.0 } else { 12.0 }))
        .rounded(px(8.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.card))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            bar(11.0, hsla(palette.theme.color.surface.secondary))
                .self_end()
                .w(relative(0.42))
                .rounded(px(6.0)),
        )
        .child(work)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(text(1.0))
                .child(text(1.0))
                .child(text(0.62)),
        )
}

impl Render for Appearance {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let picked = self.state.read(cx).remembered.get().theme;
        let state = self.state.clone();
        let pick = move |mode, window: &mut Window, cx: &mut App| {
            state.update(cx, |state, cx| state.set_theme(mode, window, cx));
        };
        let said = |text: &'static str| (SharedString::new_static(text), Look::default());
        let bold = |text: &'static str| (SharedString::new_static(text), strong(palette));
        let appearance = intro(
            vec![
                said("Choose how Fleetify looks. "),
                bold("System"),
                said(" follows your operating system's appearance and updates automatically."),
            ],
            palette,
        );
        let chat = intro(
            vec![
                said("Choose how conversations read. You can also switch from the "),
                bold("⋯"),
                said(" menu in the chat."),
            ],
            palette,
        );
        div()
            .child(heading("Appearance", palette))
            .child(appearance.max_w(px(INTRO)))
            .child(modes(picked, pick, palette, window, cx))
            .child(div().h(px(36.0)))
            .child(heading("Chat style", palette))
            .child(chat.max_w(px(INTRO)))
            .child(self.styles(palette, window, cx))
    }
}
