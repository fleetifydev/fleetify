//! What the settings pages are made of (`settings/general/_primitives.tsx`,
//! `settings/settings-ui.css`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    deferred, div, prelude::*, px, relative, AnyElement, App, Div, ElementId, FontWeight, Hsla,
    Role, SharedString, Stateful, Toggled, Window,
};
use gpui_base::motion::transition;

use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, pressable};
use crate::ui::motion::{over, Hover};
use crate::ui::rich::{rich, Look};
use crate::ui::text::{label, paragraph};

/// `transition: … 0.12s`
const FADES: Duration = Duration::from_millis(120);
const SLIDES: Duration = Duration::from_millis(180);
/// What is under a switch and a value: they stand on a line of text, which
/// leaves room for letters like a `g`.
const UNDER: f32 = 4.5;
/// How much is seen of a setting that has no effect now.
pub const DIMMED: f32 = 0.55;

/// What is said of something that went wrong, and of something that worked.
pub const RED: u32 = 0xf8_71_71;
pub const GREEN: u32 = 0x4a_de_80;

/// `--c-brd`
pub fn line(palette: Palette) -> Hsla {
    hsla(palette.theme.color.border.subtle)
}

/// `--c-brd2`
pub fn strong_line(palette: Palette) -> Hsla {
    hsla(palette.theme.color.border.strong)
}

/// `--c-srf2`
pub fn filled(palette: Palette) -> Hsla {
    hsla(palette.theme.color.surface.active)
}

/// What a group of settings is called.
pub fn heading(name: &str, palette: Palette) -> Div {
    div()
        .flex()
        .mb(px(10.0))
        .pl(px(1.0))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.dim())
        .child(label(name.to_uppercase()).spacing(0.10))
}

/// What a group's rows are in.
pub fn card(palette: Palette) -> Div {
    div()
        .mb(px(22.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.card))
}

/// A card whose settings aren't read yet.
pub fn loading(palette: Palette) -> Div {
    card(palette)
        .p(px(16.0))
        .text_size(px(13.0))
        .text_color(palette.low())
        .child(label("Loading…"))
}

/// What is said of a group before its card. The parts are in the style around
/// them, [`strong`] or in a [`code`] font.
pub fn intro(parts: Vec<(SharedString, Look)>, palette: Palette) -> Div {
    div()
        .mt(px(-6.0))
        .mb(px(16.0))
        .text_size(px(12.5))
        .line_height(relative(1.6))
        .text_color(palette.low())
        .child(rich(parts))
}

pub fn strong(palette: Palette) -> Look {
    Look {
        color: Some(palette.med()),
        weight: Some(FontWeight::SEMIBOLD),
        ..Look::default()
    }
}

pub fn code(cx: &App) -> Look {
    Look {
        family: Some(crate::assets::mono(cx)),
        ..Look::default()
    }
}

/// A setting: what it is called, what it does, and what sets it.
#[derive(IntoElement)]
pub struct Row {
    title: SharedString,
    about: Option<SharedString>,
    error: Option<SharedString>,
    is_last: bool,
    is_disabled: bool,
    control: Option<AnyElement>,
}

pub fn row(title: impl Into<SharedString>) -> Row {
    Row {
        title: title.into(),
        about: None,
        error: None,
        is_last: false,
        is_disabled: false,
        control: None,
    }
}

impl Row {
    pub fn about(mut self, about: impl Into<SharedString>) -> Self {
        self.about = Some(about.into());
        self
    }

    /// Why it couldn't be saved.
    pub fn error(mut self, error: Option<SharedString>) -> Self {
        self.error = error;
        self
    }

    pub fn last(mut self) -> Self {
        self.is_last = true;
        self
    }

    /// Shows that it has no effect now. Its control has to show so itself.
    pub fn disabled(mut self, is_disabled: bool) -> Self {
        self.is_disabled = is_disabled;
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// Sets it with a [`switch`].
    pub fn turned_by(self, switch: impl IntoElement) -> Self {
        self.control(div().flex().pb(px(UNDER)).child(switch))
    }
}

impl RenderOnce for Row {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = palette(window, cx);
        let error = hsla(palette.theme.color.error.text);
        // Its control is dimmed by itself: what lies over something else in it
        // would show that through.
        let shown = if self.is_disabled { DIMMED } else { 1.0 };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(13.0))
            .px(px(14.0))
            .when(!self.is_last, |row| {
                row.border_b_1().border_color(line(palette).opacity(shown))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .opacity(shown)
                    .child(
                        div()
                            .flex()
                            .text_size(px(13.0))
                            .line_height(relative(1.3))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.high())
                            .child(label(self.title)),
                    )
                    .children(
                        self.about
                            .map(|about| small_text(about, palette.low()).mt(px(3.0))),
                    )
                    .children(self.error.map(|why| small_text(why, error).mt(px(4.0)))),
            )
            .children(
                self.control
                    .map(|control| div().flex().flex_none().child(control)),
            )
    }
}

/// What is said under a row's title.
pub fn small_text(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(relative(1.5))
        .text_color(color)
        .child(paragraph(text))
}

/// A value that can't be changed here, at a row's end.
pub fn value(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .flex()
        .pb(px(UNDER))
        .max_w(px(260.0))
        .text_size(px(12.5))
        .text_color(palette.low())
        .child(label(text).cut())
}

/// A switch. It does nothing, and Tab passes it by, unless it `is_enabled`.
pub fn switch(
    name: impl Into<SharedString>,
    is_on: bool,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
    turn: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let shown = if is_enabled { 1.0 } else { DIMMED };
    let looks = Off::Quiet;
    any_switch(
        name.into(),
        is_on,
        looks,
        is_enabled,
        shown,
        window,
        cx,
        turn,
    )
}

/// A switch that works, of which this much is seen.
pub fn dimmed_switch(
    name: impl Into<SharedString>,
    is_on: bool,
    shown: f32,
    window: &mut Window,
    cx: &mut App,
    turn: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    any_switch(
        name.into(),
        is_on,
        Off::Quiet,
        true,
        shown,
        window,
        cx,
        turn,
    )
}

/// A switch whose thumb is white while it is off too.
pub fn bright_switch(
    name: impl Into<SharedString>,
    is_on: bool,
    window: &mut Window,
    cx: &mut App,
    turn: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    any_switch(name.into(), is_on, Off::Bright, true, 1.0, window, cx, turn)
}

/// How a switch looks that is off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Off {
    Quiet,
    Bright,
}

#[expect(clippy::too_many_arguments, reason = "the public ones take fewer")]
fn any_switch(
    name: SharedString,
    is_on: bool,
    off: Off,
    is_enabled: bool,
    shown: f32,
    window: &mut Window,
    cx: &mut App,
    turn: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    const ON: u32 = 0x40_b4_78;
    const RADIUS: f32 = 10.5;
    let palette = palette(window, cx);
    window.with_id(ElementId::Name(name.clone()), |window| {
        let slides = over(SLIDES, easing::STANDARD);
        let left = transition("left", if is_on { 17.0 } else { 2.0 }, slides, window, cx);
        let is_bright = off == Off::Bright;
        let (track, thumb): (Hsla, Hsla) = match off {
            _ if is_on => (gpui::rgb(ON).into(), gpui::white()),
            Off::Quiet => (filled(palette), palette.ghost()),
            Off::Bright => (palette.srf(), gpui::white()),
        };
        let card = hsla(palette.theme.color.surface.card);
        let seen = |color: Hsla| {
            if shown < 1.0 {
                card.blend(color.opacity(shown))
            } else {
                color
            }
        };
        let track = faded("track", seen(track), SLIDES, window, cx);
        let thumb = faded("thumb", seen(thumb), SLIDES, window, cx);
        let focus = own_focus("focus", window, cx).tab_stop(is_enabled);
        let ring = accent_ring(is_ringed(&focus, window, cx), RADIUS, 1.0, palette);
        let depth = if is_bright { 0.25 } else { 0.2 };
        let shadow = cast(gpui::black().opacity(depth), [0.0, 1.0], 2.0, 0.0);
        // `with_id` names what is kept, not the element.
        pressable(ElementId::Name(name.clone()), name)
            .role(Role::Switch)
            .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
            .track_focus(&focus)
            .relative()
            .flex_none()
            .w(px(36.0))
            .h(px(21.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(if is_on && !is_bright {
                gpui::transparent_black()
            } else {
                seen(line(palette))
            })
            .bg(track)
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(left))
                    .size(px(15.0))
                    .rounded_full()
                    .bg(thumb)
                    .when(is_on || is_bright, |thumb| thumb.shadow(vec![shadow])),
            )
            .children(ring)
            .map(|switch| {
                if is_enabled {
                    switch.on_click(move |_, window, cx| turn(window, cx))
                } else {
                    switch.cursor_default()
                }
            })
    })
}

/// The ring in the accent's colour that a control gets from the keyboard:
/// `box-shadow: 0 0 0 3px`. Goes into the control, whose corners are `radius`
/// and whose border is `border`.
pub fn accent_ring(
    is_shown: bool,
    radius: f32,
    border: f32,
    palette: Palette,
) -> Option<impl IntoElement> {
    const WIDTH: f32 = 3.0;
    is_shown.then(|| {
        deferred(
            div()
                .absolute()
                .inset(px(-WIDTH - border))
                .rounded(px(radius + WIDTH))
                .border(px(WIDTH))
                .border_color(hsla(palette.theme.color.tint).opacity(0.45)),
        )
    })
}

/// The colours of a button.
#[derive(Clone, Copy)]
pub struct Tone {
    pub text: Hsla,
    pub fill: Hsla,
    pub edge: Hsla,
}

/// A button's colours at rest and under the pointer.
#[derive(Clone, Copy)]
pub struct Tones {
    pub rest: Tone,
    pub hovered: Tone,
}

impl Tones {
    /// The same whether the pointer is on it or not.
    pub fn steady(tone: Tone) -> Self {
        Self {
            rest: tone,
            hovered: tone,
        }
    }

    /// An outline that fills.
    pub fn ghost(palette: Palette) -> Self {
        let rest = Tone {
            text: palette.high(),
            fill: filled(palette).opacity(0.0),
            edge: line(palette),
        };
        Self {
            rest,
            hovered: Tone {
                fill: filled(palette),
                edge: strong_line(palette),
                ..rest
            },
        }
    }

    /// A quieter one, on a surface of its own (`.s-btn-outline`).
    pub fn outline(palette: Palette) -> Self {
        Self {
            rest: Tone {
                text: palette.med(),
                fill: palette.srf(),
                edge: line(palette),
            },
            hovered: Tone {
                text: palette.high(),
                fill: filled(palette),
                edge: strong_line(palette),
            },
        }
    }

    /// An outline that stays as it is.
    pub fn still(palette: Palette) -> Self {
        Self::steady(Tone {
            text: palette.med(),
            fill: gpui::transparent_black(),
            edge: line(palette),
        })
    }

    /// For what can't be taken back.
    pub fn danger() -> Self {
        let red: Hsla = gpui::rgb(RED).into();
        let tone = |fill, edge| Tone {
            text: red,
            fill: red.opacity(fill),
            edge: red.opacity(edge),
        };
        Self {
            rest: tone(0.10, 0.30),
            hovered: tone(0.18, 0.45),
        }
    }

    /// Solid, for what a group is there for.
    pub fn primary(palette: Palette) -> Self {
        Self::steady(Tone {
            text: hsla(palette.theme.color.surface.card),
            fill: palette.high(),
            edge: gpui::transparent_black(),
        })
    }
}

/// A small button on a surface of its own, for what is done with a thing in a
/// list.
pub fn quiet(palette: Palette) -> Tones {
    Tones::steady(Tone {
        text: palette.high(),
        fill: filled(palette),
        edge: line(palette),
    })
}

/// A button with a border and corners of `radius`; its size is the caller's.
/// Tab passes it by unless it `is_enabled`.
pub fn button(
    name: impl Into<SharedString>,
    tones: Tones,
    radius: f32,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = palette(window, cx);
    let name = name.into();
    window.with_id(ElementId::Name(name.clone()), |window| {
        let hover = Hover::of("hover", window, cx);
        let tone = if is_enabled && hover.is_on(cx) {
            tones.hovered
        } else {
            tones.rest
        };
        let text = faded("text", tone.text, FADES, window, cx);
        let fill = faded("fill", tone.fill, FADES, window, cx);
        let edge = faded("edge", tone.edge, FADES, window, cx);
        let focus = own_focus("focus", window, cx).tab_stop(is_enabled);
        let ring = accent_ring(is_ringed(&focus, window, cx), radius, 1.0, palette);
        pressable(ElementId::Name(name.clone()), name)
            .track_focus(&focus)
            .relative()
            .flex_none()
            .justify_center()
            .rounded(px(radius))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_color(text)
            .on_hover(hover.listen())
            .children(ring)
            .when(!is_enabled, |button| button.cursor_default())
    })
}

/// The usual size of a button here: `padding: 6px 12px`, its words at 12.5.
pub fn medium(button: Stateful<Div>) -> Stateful<Div> {
    button
        .gap(px(5.0))
        .py(px(6.0))
        .px(px(12.0))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
}

/// The small one: `padding: 4px 9px`, at 11.5.
pub fn small(button: Stateful<Div>) -> Stateful<Div> {
    button
        .py(px(4.0))
        .px(px(9.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::NORMAL)
}
