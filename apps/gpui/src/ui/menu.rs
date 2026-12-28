//! The rows and surfaces of the menus (`.ctx-menu`, `.account-menu`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, App, Bounds, BoxShadow, ClickEvent, Div,
    ElementId, FocusHandle, FontWeight, KeyDownEvent, Pixels, SharedString, Stateful, Window,
};

use crate::assets::Icon;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::strut;
use crate::ui::text::label;

type OnPress = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Which of the two menus a row is in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The session's and the list's: words only.
    Words,
    /// The account's: an icon before each.
    Icons,
}

/// What is at a row's end.
enum End {
    /// A letter that does the same.
    Key(SharedString),
    /// A value.
    Note(SharedString),
    /// The row leads to a page.
    More,
    /// The row leads out of the app.
    Out,
    /// The row is the chosen one.
    Tick,
    /// Whether it is on, which a press changes.
    Switch(bool),
}

/// A row of a menu.
#[derive(IntoElement)]
pub struct MenuRow {
    kind: Kind,
    name: SharedString,
    icon: Option<Icon>,
    ends: Vec<End>,
    is_back: bool,
    is_danger: bool,
    is_disabled: bool,
    on_press: Option<OnPress>,
}

pub fn row(kind: Kind, name: impl Into<SharedString>) -> MenuRow {
    MenuRow {
        kind,
        name: name.into(),
        icon: None,
        ends: Vec::new(),
        is_back: false,
        is_danger: false,
        is_disabled: false,
        on_press: None,
    }
}

impl MenuRow {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.ends.push(End::Key(key.into()));
        self
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.ends.push(End::Note(note.into()));
        self
    }

    pub fn more(mut self) -> Self {
        self.ends.push(End::More);
        self
    }

    pub fn leads_out(mut self) -> Self {
        self.ends.push(End::Out);
        self
    }

    pub fn ticked(mut self, on: bool) -> Self {
        self.ends.extend(on.then_some(End::Tick));
        self
    }

    pub fn switched(mut self, on: bool) -> Self {
        self.ends.push(End::Switch(on));
        self
    }

    /// The row that leads back from a page, with the page's name.
    pub fn back(mut self) -> Self {
        self.is_back = true;
        self
    }

    pub fn danger(mut self) -> Self {
        self.is_danger = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.is_disabled = disabled;
        self
    }

    pub fn on_press(
        mut self,
        on_press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_press = Some(Box::new(on_press));
        self
    }
}

impl RenderOnce for MenuRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = palette(window, cx);
        let words = self.kind == Kind::Words;
        let color = if self.is_disabled {
            palette.ghost()
        } else if self.is_danger {
            gpui::rgb(palette.pick(0xe5_73_5f, 0xd0_45_3a)).into()
        } else {
            palette.fg(0.92)
        };
        let small = |text: SharedString| {
            div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(text))
        };
        let end = |end: End| match end {
            End::Key(key) if words => small(key).text_size(px(12.0)),
            End::Key(key) => div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(key).spacing(0.03)),
            End::Note(note) => small(note),
            End::More => div()
                .flex_none()
                .ml(px(if words { -2.0 } else { -4.0 }))
                .text_color(palette.dim())
                .child(icon(Icon::ChevronRight, 14.0)),
            End::Out => div()
                .flex_none()
                .text_color(palette.dim())
                .child(icon(Icon::ArrowUpRight, 14.0)),
            End::Tick => div()
                .flex_none()
                .text_color(palette.high())
                .child(icon(Icon::Check, 14.0)),
            End::Switch(is_on) => {
                let (track, knob) = if is_on {
                    (palette.high(), hsla(palette.theme.color.surface.card))
                } else {
                    (palette.fg(0.2), gpui::white())
                };
                div()
                    .relative()
                    .flex_none()
                    .w(px(28.0))
                    .h(px(16.0))
                    .rounded_full()
                    .bg(track)
                    .child(
                        div()
                            .absolute()
                            .top(px(2.0))
                            .left(px(if is_on { 14.0 } else { 2.0 }))
                            .size(px(12.0))
                            .rounded_full()
                            .bg(knob),
                    )
            }
        };
        let leading = if self.is_back {
            let back = icon(Icon::ChevronLeft, if words { 15.0 } else { 16.0 });
            let place = div().flex().flex_none().justify_center();
            let place = place.when(!words, |place| place.w(px(18.0)));
            Some(place.text_color(palette.dim()).child(back))
        } else {
            self.icon.map(|which| {
                div()
                    .flex()
                    .justify_center()
                    .flex_none()
                    .w(px(18.0))
                    .text_color(palette.fg(0.8))
                    .child(icon(which, 16.0).stroke(1.75))
            })
        };
        let gap = match (words, self.is_back) {
            (true, true) => 6.0,
            (true, false) => 8.0,
            (false, _) => 10.0,
        };
        pressable(ElementId::Name(self.name.clone()), self.name.clone())
            .w_full()
            .h(px(if words { 30.0 } else { 28.0 }))
            .gap(px(gap))
            .px(px(if words { 10.0 } else { 9.0 }))
            .when(words && self.is_back, |row| row.pl(px(6.0)))
            .rounded(px(7.0))
            .text_size(px(13.5))
            .text_color(color)
            .when(self.is_back, |row| row.font_weight(FontWeight::SEMIBOLD))
            .children(leading)
            .child(div().flex_1().min_w_0().child(label(self.name).cut()))
            .children(self.ends.into_iter().map(end))
            .map(|row| {
                if self.is_disabled {
                    return row.cursor_default();
                }
                let washed = palette.fg(0.085);
                row.hover(|style| style.bg(washed))
                    .focus_visible(|style| style.bg(washed))
                    .when_some(self.on_press, |row, on_press| row.on_click(on_press))
            })
    }
}

/// The hairline between a menu's parts.
pub fn separator(kind: Kind, palette: Palette) -> Div {
    let line = div()
        .absolute()
        .top(px(5.0))
        .left(px(if kind == Kind::Words { 10.0 } else { 9.0 }))
        .right(px(if kind == Kind::Words { 10.0 } else { 9.0 }))
        .h(palette.hairline())
        .bg(palette.fg(0.13));
    let height = strut(10.5, palette.scale);
    div().flex_none().relative().child(height).child(line)
}

/// A line of a menu that is no row.
pub fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .py(px(6.0))
        .px(px(10.0))
        .text_size(px(12.5))
        .text_color(palette.dim())
        .child(label(text))
}

/// Where a menu is that belongs to a button.
#[derive(Clone, Copy)]
pub enum Place {
    /// So far from the window's top.
    Under(Pixels),
    /// So far from its bottom, as there is no room under the button.
    Over(Pixels),
}

/// The place of a menu of this `height` that belongs to `button`.
pub fn place(button: Bounds<Pixels>, height: f32, window: &Window) -> Place {
    const APART: Pixels = px(4.0);
    let whole = window.viewport_size().height;
    let needs = px(height) + APART;
    if whole - button.bottom() < needs && button.top() >= needs {
        Place::Over(whole - button.top() + APART)
    } else {
        Place::Under(button.bottom() + APART)
    }
}

impl Place {
    /// Puts `menu` there, moved `up` by this much.
    pub fn put<E: Styled>(self, menu: E, up: f32) -> E {
        match self {
            Self::Under(top) => menu.top(top - px(up)),
            Self::Over(bottom) => menu.bottom(bottom + px(up)),
        }
    }
}

/// Lets the arrow keys go up and down a menu's rows, round and round. Says
/// whether `event` was one of them.
pub fn go_round(
    rows: &[FocusHandle],
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let count = rows.len();
    let at = rows.iter().position(|focus| focus.is_focused(window));
    let to = match (&*event.keystroke.key, at) {
        ("down", at) => at.map_or(0, |at| (at + 1) % count),
        ("up", at) => at.map_or(count - 1, |at| (at + count - 1) % count),
        _ => return false,
    };
    cx.stop_propagation();
    rows[to].focus(window, cx);
    true
}

const SETTLES: Duration = Duration::from_millis(140);
const TURNS: Duration = Duration::from_millis(180);

/// `--float-ring`, and the shadow of the menus and cards that float.
pub fn float_shadows(palette: Palette) -> Vec<BoxShadow> {
    let mut shadows = palette.shadows(palette.theme.shadow.float_ring);
    shadows.push(cast(gpui::black().opacity(0.45), [0.0, 14.0], 36.0, -10.0));
    shadows
}

/// The surface the session's and the list's menus are on.
pub fn float(id: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .occlude()
        .rounded(px(12.0))
        .bg(hsla(palette.theme.color.surface.float))
        .shadow(float_shadows(palette))
}

/// Lets a menu come in: it fades, and settles from a little below.
pub fn coming_in(id: &'static str, menu: Stateful<Div>) -> impl IntoElement {
    let settling = Animation::new(SETTLES).with_easing(curve(easing::SETTLE));
    div()
        .id(id)
        .absolute()
        .inset_0()
        .child(menu)
        .with_animation("in", settling, |menu, time| {
            let below = px(3.0 * (1.0 - time));
            menu.opacity(time).top(below).bottom(-below)
        })
}

/// Lets a menu's page come in, from the right.
pub fn page(id: &'static str, page: Div) -> impl IntoElement {
    let turning = Animation::new(TURNS).with_easing(curve(easing::SETTLE));
    page.relative().with_animation(id, turning, |page, time| {
        page.opacity(time).left(px(6.0 * (1.0 - time)))
    })
}
