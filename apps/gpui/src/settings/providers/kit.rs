//! What the cards of this page are made of.

use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_desktop::host::DesktopHost;
use fleetify_host::load_agents;
use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::settings::providers::{Standing, Tone as Mood};
use gpui::{
    div, prelude::*, px, radians, svg, Animation, AnimationExt as _, AnyElement, App,
    ClipboardItem, Context, Div, ElementId, Entity, Focusable, FontWeight, Hsla, MouseButton, Role,
    SharedString, Stateful, Task, Toggled, Transformation, Window,
};
use gpui_base::input::InputState;
use gpui_base::motion::transition;
use serde_json::Value;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::assets::{mono, Icon};
use crate::settings::parts::{
    button, dimmed_switch, filled, line, strong_line, Tone, Tones, DIMMED, RED,
};
use crate::state::AppState;
use crate::theme::{curve, hsla, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::mark::loader;
use crate::ui::motion::over;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

pub const GREEN: u32 = 0x40_b4_78;
pub const AMBER: u32 = 0xea_b3_08;
/// `--c-link`, which no theme sets.
pub const LINK: u32 = 0x4f_8a_ff;

/// Draws the view again whenever what is kept changes.
pub fn redrawn_by<T: 'static, V: 'static>(
    mut kept: watch::Receiver<T>,
    cx: &mut Context<V>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        while kept.changed().await.is_ok() {
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        }
    })
}

/// Changes something of the catalogue, and reads it again before it answers.
pub fn change<F>(
    state: &Entity<AppState>,
    cx: &App,
    work: impl FnOnce(Arc<dyn DesktopHost>) -> F,
) -> JoinHandle<Value>
where
    F: Future<Output = Value> + Send + 'static,
{
    let state = state.read(cx);
    let (services, agents) = (state.services.clone(), state.agents.clone());
    let work = work(services.clone());
    state.runtime.spawn(async move {
        let answer = work.await;
        load_agents(&*services, &agents).await;
        answer
    })
}

/// What is said of a key that couldn't be saved, where nothing says why.
pub const NOT_SAVED: &str = "Key save failed.";

/// Why something didn't work, or `otherwise` where it doesn't say.
pub fn why(answer: &Value, otherwise: &str) -> SharedString {
    let why = answer["error"].as_str().filter(|why| !why.is_empty());
    why.unwrap_or(otherwise).to_owned().into()
}

/// A line of text.
pub fn words(text: impl Into<SharedString>, size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .text_size(px(size))
        .text_color(color)
        .child(label(text))
}

/// Text over as many lines as it needs.
pub fn prose(text: impl Into<SharedString>, size: f32, color: Hsla) -> Div {
    /// How wide all of it can be at least.
    const ROOM: f32 = 440.0;
    div()
        .text_size(px(size))
        .text_color(color)
        .child(paragraph(text).in_room_of(ROOM))
}

/// Something that went wrong.
pub fn wrong(text: impl Into<SharedString>, size: f32) -> Div {
    prose(text, size, gpui::rgb(RED).into())
}

/// The words over a part of a card.
pub fn title(text: impl Into<SharedString>, palette: Palette) -> Div {
    words(text, 12.0, palette.high()).font_weight(FontWeight::MEDIUM)
}

/// The words over a group of cards.
pub fn group_title(text: &str, palette: Palette) -> Div {
    crate::settings::parts::heading(text, palette).mt(px(4.0))
}

/// What is said under the cards.
pub fn footnote(text: &'static str, palette: Palette) -> Div {
    prose(text, 11.5, palette.dim()).mt(px(6.0)).pl(px(2.0))
}

/// A small green word beside a name (`.s-tag`).
pub fn tag(text: &str) -> Div {
    let green: Hsla = gpui::rgb(GREEN).into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(17.0))
        .px(px(6.0))
        .rounded(px(5.0))
        .bg(green.opacity(0.14))
        .text_size(px(9.0))
        .font_weight(FontWeight::BOLD)
        .text_color(green)
        .child(label(text.to_uppercase()).spacing(0.06))
}

/// The dot of a [`pill`].
pub fn dot_drawing() -> gpui::Svg {
    svg()
        .data(br##"<svg xmlns="http://www.w3.org/2000/svg" width="7" height="7" viewBox="0 0 7 7"><circle cx="3.5" cy="3.5" r="3.5" fill="#000"/></svg>"##)
        .flex_none()
        .size(px(7.0))
}

/// The same, while something goes on: `thinking-wave 1.4s ease-in-out infinite`.
pub fn waving_dot(color: Hsla) -> impl IntoElement {
    const EASE_IN_OUT: CubicBezier = CubicBezier {
        x1: 0.42,
        y1: 0.0,
        x2: 0.58,
        y2: 1.0,
    };
    let along = curve(EASE_IN_OUT);
    let waving = Animation::new(Duration::from_millis(1400))
        .repeat()
        .with_max_fps(30.0);
    dot_drawing()
        .relative()
        .text_color(color)
        .with_animation("wave", waving, move |dot, time| {
            let up = match time {
                time if time < 0.3 => along(time / 0.3),
                time if time < 0.6 => 1.0 - along((time - 0.3) / 0.3),
                _ => 0.0,
            };
            dot.top(px(-4.0 * up)).opacity(0.22 + 0.78 * up)
        })
}

/// How an agent or a provider stands (`ConnectionStatusPill`).
pub fn pill(standing: &Standing, palette: Palette) -> Div {
    let color = match standing.tone {
        Mood::Good => gpui::rgb(GREEN).into(),
        Mood::Idle => palette.ghost(),
        Mood::Bad => gpui::rgb(RED).into(),
        Mood::Pending => gpui::rgb(AMBER).into(),
    };
    let mark = if standing.is_busy {
        loader(12.0, palette.med()).into_any_element()
    } else if standing.tone == Mood::Pending {
        waving_dot(color).into_any_element()
    } else {
        dot_drawing().text_color(color).into_any_element()
    };
    let says = words(standing.text.clone(), 12.0, palette.med());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .child(mark)
        .child(says.font_weight(FontWeight::MEDIUM))
}

/// "▸", which turns down once what it stands for is open.
pub fn arrow(is_open: bool, palette: Palette, window: &mut Window, cx: &mut App) -> Div {
    let turns = over(Duration::from_millis(150), easing::EASE);
    let quarter = if is_open { 1.0 } else { 0.0 };
    let quarter = transition("arrow", quarter, turns, window, cx);
    let turned = Transformation::rotate(radians(quarter * std::f32::consts::FRAC_PI_2));
    div().flex().flex_none().items_center().child(
        svg()
            .data(br##"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="12" viewBox="0 0 6 12"><path d="M.4 3.3v6L5.7 6.3z" fill="#000"/></svg>"##)
            .flex_none()
            .w(px(6.0))
            .h(px(12.0))
            .text_color(palette.dim())
            .with_transformation(turned),
    )
}

/// A card.
pub fn card(palette: Palette) -> Div {
    div()
        .mb(px(10.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.card))
}

type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

/// The part of a card that always shows.
pub struct Header {
    pub tool: SharedString,
    pub name: SharedString,
    pub about: SharedString,
    pub is_default: bool,
    pub standing: Standing,
    pub is_open: bool,
    /// How far the arrow is from what is before it.
    pub before_arrow: f32,
    /// Between the pill and the arrow.
    pub action: Option<AnyElement>,
    /// Opens the card, or closes it.
    pub turn: OnPress,
    pub switch: Option<HeaderSwitch>,
}

pub struct HeaderSwitch {
    pub is_on: bool,
    /// Whether the whole header is dimmed while it is off.
    pub dims: bool,
    /// What is said of it when it is on, and when it is off.
    pub titles: (&'static str, &'static str),
    pub turn: OnPress,
}

impl Header {
    pub fn show(self, palette: Palette, window: &mut Window, cx: &mut App) -> Div {
        let is_dim = matches!(&self.switch, Some(switch) if switch.dims && !switch.is_on);
        let seen = if is_dim { DIMMED } else { 1.0 };
        let fades = over(Duration::from_millis(150), easing::EASE);
        let seen = transition("seen", seen, fades, window, cx);
        let arrow = arrow(self.is_open, palette, window, cx).ml(px(self.before_arrow));
        let named = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(words(self.name.clone(), 13.0, palette.high()).font_weight(FontWeight::MEDIUM))
            .children(self.is_default.then(|| tag("Default")));
        let texts = div().flex_1().min_w_0().child(named).child(
            div()
                .flex()
                .mt(px(2.0))
                .text_size(px(11.5))
                .text_color(palette.low())
                .child(label(self.about).cut()),
        );
        let turn = self.turn.clone();
        // Two buttons can't be in one another: one beside the arrow stands
        // before what turns the card.
        let has_action = self.action.is_some();
        let pill = pill(&self.standing, palette);
        let opens = ringed(
            pressable("open", self.name.clone()),
            "open",
            4.0,
            window,
            cx,
        )
        .aria_expanded(self.is_open)
        .flex_1()
        .min_w_0()
        .gap(px(12.0))
        .child(logo(self.tool, 20.0))
        .child(texts)
        .on_click(move |_, window, cx| turn(window, cx));
        let (opens, rest) = if has_action {
            let turn = self.turn.clone();
            let arrow = div()
                .id("arrow")
                .cursor_pointer()
                .child(arrow)
                .on_click(move |_, window, cx| turn(window, cx));
            let rest = div().flex().flex_none().items_center().gap(px(12.0));
            (
                opens,
                Some(rest.child(pill).children(self.action).child(arrow)),
            )
        } else {
            (opens.child(pill).child(arrow), None)
        };
        let switch = self.switch.map(|switch| {
            let title = if switch.is_on {
                switch.titles.0
            } else {
                switch.titles.1
            };
            let turn = switch.turn;
            let shown = dimmed_switch(self.name, switch.is_on, seen, window, cx, move |w, cx| {
                turn(w, cx);
            });
            // The switch stands on a line of text there, which lifts it.
            let raised = div().id("switch").flex().flex_none().pb(px(4.0));
            titled(raised, title).child(shown)
        });
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .py(px(12.0))
            .px(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.0))
                    .opacity(seen)
                    .child(opens)
                    .children(rest),
            )
            .children(switch)
    }
}

/// A button's room around its words, as CSS has it for one with no border.
/// [`button`] always has one of a pixel.
fn borderless(button: Stateful<Div>, y: f32, x: f32) -> Stateful<Div> {
    button.py(px(y - 1.0)).px(px(x - 1.0))
}

fn lettered(button: Stateful<Div>, size: f32, weight: FontWeight) -> Stateful<Div> {
    button.gap(px(6.0)).text_size(px(size)).font_weight(weight)
}

/// A button on a surface of its own, as wide as its words.
pub fn ghost(
    name: impl Into<SharedString>,
    palette: Palette,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let tones = Tones::steady(Tone {
        text: palette.med(),
        fill: palette.srf(),
        edge: line(palette),
    });
    let button = button(name, tones, 8.0, is_enabled, window, cx);
    lettered(button.py(px(6.0)).px(px(12.0)), 12.0, FontWeight::MEDIUM)
}

/// As [`ghost`], with nothing behind its words.
pub fn outlined(
    name: impl Into<SharedString>,
    palette: Palette,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let tones = Tones::steady(Tone {
        text: palette.high(),
        fill: gpui::transparent_black(),
        edge: line(palette),
    });
    let button = button(name, tones, 7.0, is_enabled, window, cx);
    lettered(button.py(px(6.0)).px(px(12.0)), 12.0, FontWeight::MEDIUM)
}

/// The tones of a button that stands out, `shown` in part while it can't be
/// pressed. Its words stay opaque: as in a browser, it fades as a whole.
pub fn lit(palette: Palette, shown: f32) -> Tones {
    let mut tones = Tones::primary(palette);
    for tone in [&mut tones.rest, &mut tones.hovered] {
        tone.fill = tone.fill.opacity(shown);
    }
    tones
}

/// A solid button with this room around its words.
pub fn primary(
    name: impl Into<SharedString>,
    [y, x, radius]: [f32; 3],
    palette: Palette,
    shown: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let button = button(name, lit(palette, shown), radius, shown >= 1.0, window, cx);
    lettered(borderless(button, y, x), 12.0, FontWeight::SEMIBOLD)
}

/// "✕ Disconnect"
pub fn disconnect(window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let tones = Tones::steady(Tones::danger().rest);
    let button = button("Disconnect", tones, 7.0, true, window, cx);
    lettered(button.py(px(6.0)).px(px(12.0)), 12.0, FontWeight::MEDIUM)
        .child(icon(Icon::X, 11.0))
        .child(label("Disconnect"))
}

/// A small outline (`ghostBtn` of the sign-in panels).
pub fn slim(
    name: impl Into<SharedString>,
    palette: Palette,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let button = button(name, Tones::still(palette), 6.0, is_enabled, window, cx);
    lettered(button.py(px(4.0)).px(px(10.0)), 12.0, FontWeight::MEDIUM).gap(px(5.0))
}

/// Words to press, with nothing around them.
pub fn plain(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    ringed(pressable(name, name), name, 2.0, window, cx)
        .flex_none()
        .gap(px(5.0))
        .text_size(px(12.0))
        .text_color(palette.dim())
}

/// A page on the web, in words to press.
pub fn link(
    text: &'static str,
    size: f32,
    mark: f32,
    to: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let to = to.into();
    ringed(pressable(text, text), text, 2.0, window, cx)
        .role(Role::Link)
        .flex_none()
        .gap(px(4.0))
        .text_size(px(size))
        .text_color(gpui::rgb(LINK))
        .child(label(text))
        .child(icon(Icon::ExternalLink, mark))
        .on_click(move |_, _, cx| cx.open_url(&to))
}

/// The state of a field that shows dots for what is typed.
pub fn secret<V: 'static>(
    hint: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let state = field::field(hint, window, cx);
    state.update(cx, |state, cx| state.set_masked(true, window, cx));
    state
}

/// What is typed in a field, without the spaces around it.
pub fn typed(field: &Entity<InputState>, cx: &App) -> String {
    field.read(cx).value().trim().to_owned()
}

pub fn clear<V: 'static>(field: &Entity<InputState>, window: &mut Window, cx: &mut Context<V>) {
    field.update(cx, |field, cx| field.set_value("", window, cx));
}

/// How the box of a field looks.
#[derive(Clone, Copy)]
pub struct Boxed {
    pub radius: f32,
    pub y: f32,
    pub x: f32,
    pub size: f32,
    pub is_mono: bool,
    /// On the card's colour, not on a surface of its own.
    pub is_flat: bool,
    /// Whether its edge is stronger while it has the keyboard.
    pub is_lit: bool,
}

impl Boxed {
    pub const FIELD: Self = Self {
        radius: 7.0,
        y: 7.0,
        x: 10.0,
        size: 12.5,
        is_mono: true,
        is_flat: false,
        is_lit: false,
    };

    pub fn show<V: 'static>(
        self,
        field: &Entity<InputState>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Div {
        let focus = field.focus_handle(cx);
        let edge = if self.is_lit && focus.is_focused(window) {
            strong_line(palette)
        } else {
            line(palette)
        };
        let fill = if self.is_flat {
            hsla(palette.theme.color.surface.card)
        } else {
            palette.srf()
        };
        let hint = if self.is_lit {
            palette.ghost()
        } else {
            // What a browser gives a field that says nothing about it.
            palette.high().opacity(0.5)
        };
        div()
            .min_w_0()
            .py(px(self.y))
            .px(px(self.x))
            .rounded(px(self.radius))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_size(px(self.size))
            .text_color(palette.high())
            .cursor_text()
            .when(self.is_mono, |field| field.font_family(mono(cx)))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The room around the words is the field's too.
                if !focus.is_focused(window) {
                    focus.focus(window, cx);
                }
            })
            .child(field::hinted(field, hint, palette, cx))
    }
}

/// The button in a field that shows what is typed, or hides it again.
pub fn eye(field: &Entity<InputState>, palette: Palette, window: &mut Window, cx: &mut App) -> Div {
    let is_hidden = field.read(cx).presentation().is_masked();
    let (title, shown) = if is_hidden {
        ("Reveal", Icon::Eye)
    } else {
        ("Hide", Icon::EyeOff)
    };
    let field = field.clone();
    let button = ringed(pressable("eye", title), "eye", 5.0, window, cx)
        .justify_center()
        .size(px(24.0))
        .rounded(px(5.0))
        .text_color(palette.dim())
        .child(icon(shown, 13.0))
        .on_click(move |_, window, cx| {
            field.update(cx, |field, cx| field.toggle_masked(window, cx));
        });
    div()
        .absolute()
        .right(px(6.0))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(titled(button, title))
}

/// Says "Copied" for a moment after something was copied.
#[derive(Default)]
pub struct Copied {
    until: Option<Task<()>>,
}

impl Copied {
    pub fn is_on(&self) -> bool {
        self.until.is_some()
    }

    /// Copies `text`. `of` finds this in the view.
    pub fn copy<V: 'static>(
        &mut self,
        text: String,
        shows: Duration,
        of: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.until = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(shows).await;
            let _ = this.update(cx, |this, cx| {
                of(this).until = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// A command with a button that copies it (`.s-cmd`). `rest` is the button's
/// mark while it doesn't say that it copied.
pub fn command(
    name: &'static str,
    text: impl Into<SharedString>,
    (rest, is_copied): (Icon, bool),
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
    copy: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let tones = Tones {
        rest: Tone {
            text: palette.dim(),
            fill: filled(palette).opacity(0.0),
            edge: gpui::transparent_black(),
        },
        hovered: Tone {
            text: palette.high(),
            fill: filled(palette),
            edge: gpui::transparent_black(),
        },
    };
    let (mark, says) = if is_copied {
        (Icon::Check, "Copied")
    } else {
        (rest, "Copy")
    };
    let copies = button(name, tones, 7.0, true, window, cx)
        .gap(px(5.0))
        .py(px(3.0))
        .px(px(8.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(mark, 12.0))
        .child(label(says))
        .on_click(move |_, window, cx| copy(window, cx));
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .py(px(9.0))
        .px(px(12.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .child(
            div()
                .flex()
                .min_w_0()
                .font_family(mono(cx))
                .text_size(px(12.0))
                .text_color(palette.med())
                .child(label(text).cut()),
        )
        .child(copies)
}

/// A browser's own check box, which today's lists have.
pub fn check_box(is_on: bool) -> Div {
    const BLUE: u32 = 0x00_75_ff;
    const GREY: u32 = 0x76_76_76;
    let shape = div().flex().flex_none().size(px(13.0)).rounded(px(2.5));
    if !is_on {
        return shape
            .border_1()
            .border_color(gpui::rgb(GREY))
            .bg(gpui::white());
    }
    shape.bg(gpui::rgb(BLUE)).child(
        svg()
            .data(br##"<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 13 13" fill="none"><path d="M2.7 6.6 5.3 9.2 10.3 3.9" stroke="#000" stroke-width="1.9"/></svg>"##)
            .size(px(13.0))
            .text_color(gpui::white()),
    )
}

/// A model that can be ticked, in a grid of two.
pub fn tick_row(
    id: impl Into<ElementId>,
    name: SharedString,
    is_on: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let key = SharedString::from(format!("{id:?}"));
    ringed(pressable(id, name), key, 6.0, window, cx)
        .role(Role::CheckBox)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .w_full()
        .min_w_0()
        .gap(px(8.0))
        .py(px(6.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .text_color(palette.high())
        .when(is_on, |row| row.bg(palette.srf()))
        .child(check_box(is_on))
}

/// Rows in two columns of the same width, 6 px apart.
pub fn grid(rows: Vec<AnyElement>) -> Div {
    let mut lines = div().flex().flex_col().gap(px(6.0));
    let mut rows = rows.into_iter();
    while let Some(first) = rows.next() {
        let half = |row: Option<AnyElement>| div().flex_1().w(px(0.0)).min_w_0().children(row);
        let line = div()
            .flex()
            .gap(px(6.0))
            .child(half(Some(first)))
            .child(half(rows.next()));
        lines = lines.child(line);
    }
    lines
}

/// Whether new chats open with what the card is of, and a button that makes
/// them. `is_agent` is what it is called, and how large the words are.
pub fn default_row(
    is_default: bool,
    is_agent: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
    make: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let (size, says) = match (is_agent, is_default) {
        (true, true) => (
            11.5,
            "This agent is your Fleet default — new chats open with it.",
        ),
        (true, false) => (11.5, "Use this agent as Fleet's default for new chats."),
        (false, true) => (
            12.0,
            "This provider is your Fleet default — new chats open with it.",
        ),
        (false, false) => (12.0, "Use this provider as Fleet's default for new chats."),
    };
    let does = if is_default {
        div()
            .flex()
            .flex_none()
            .py(px(6.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.med())
            .opacity(0.7)
            .child(label("✓ Default"))
            .into_any_element()
    } else {
        ghost("Make default", palette, true, window, cx)
            .child(label("Make default"))
            .on_click(move |_, window, cx| make(window, cx))
            .into_any_element()
    };
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(prose(says, size, palette.low()).min_w_0())
        .child(does)
}

/// What the system calls where keys are kept (`lib/key-store-name.ts`).
pub const KEY_STORE: &str = if cfg!(target_os = "macos") {
    "Keychain"
} else if cfg!(windows) {
    "Credential Manager"
} else {
    "your system keyring"
};
