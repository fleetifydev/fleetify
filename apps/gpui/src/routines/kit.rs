//! What the routines' pages are made of.

use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{Persona, Session};
use fleetify_desktop::system::local_offset;
use fleetify_viewmodel::agents::{models, modes};
use fleetify_viewmodel::routines::{labels, Book, Routine, Run, Schedule, Status, Target};
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, FontWeight, Hsla,
    MouseButton, SharedString, Stateful, TransformationMatrix, Window,
};
use gpui_base::input::InputState;
use gpui_base::motion::transition;

use crate::assets::{mono, Icon};
use crate::plugins::kit::{button, card, edge, surface, words, Skin};
use crate::settings::parts::{filled, line, Tone, Tones, RED};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui::field::hinted;
use crate::ui::high;
use crate::ui::icon::{icon, paint_svg};
use crate::ui::logo::logo;
use crate::ui::mark::loader;
use crate::ui::motion::over;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How quickly a control looks otherwise under the pointer.
const QUICK: Duration = Duration::from_millis(80);

/// Of a run that went well, one that goes on, and one that failed.
const WENT_WELL: u32 = 0x86_ef_ac;
const GOES_ON: u32 = 0x93_c5_fd;
const NEEDS_USER: u32 = 0xea_b3_08;
/// Of a reason, and of a share of good runs that is so-so.
pub const UNEASY: u32 = 0xfd_ba_74;

/// What a page is drawn from.
#[derive(Clone)]
pub struct Scene {
    pub palette: Palette,
    pub book: Arc<Book>,
    /// Unix milliseconds.
    pub now: i64,
}

impl Scene {
    pub fn new(palette: Palette, book: Arc<Book>) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        Self { palette, book, now }
    }

    /// "3h ago".
    pub fn past(&self, at: i64) -> String {
        labels::past(at, self.now, local_offset)
    }

    /// When a routine runs next.
    pub fn next(&self, routine: &Routine) -> String {
        labels::next(routine, self.now, local_offset)
    }
}

/// What a routine works with.
pub struct Facts {
    /// The agent, and its model in words.
    pub agent: String,
    pub model: String,
    /// What its agent may do without asking.
    mode: Option<(Tint, String)>,
    /// The ready-made agent it starts as.
    pub persona: Option<String>,
    /// The user's session it works in.
    pub session: Option<Arc<Session>>,
    /// The folder it works in.
    pub folder: String,
}

impl Facts {
    pub fn of(routine: &Routine, personas: &[Persona], state: &AppState) -> Self {
        let session = routine
            .resume_session_id
            .as_ref()
            .filter(|_| routine.target == Target::Resume)
            .and_then(|id| state.session_row(id));
        // A session of the user's has its own agent, and its own folder.
        let folder = match (&session, routine.target) {
            (Some(session), _) => &*session.project_path,
            (None, Target::New) => &routine.project_path,
            (None, Target::Resume) => "",
        };
        let (agent, model, mode) = match &session {
            Some(session) => (
                &session.tool,
                session.model_name.as_deref(),
                &session.permission_mode,
            ),
            None => (
                &routine.provider,
                Some(&*routine.model_id),
                &routine.permission_mode,
            ),
        };
        let lineup = state.lineup();
        let all = modes::permission_of(&lineup.agents, agent).modes();
        let mode = modes::current(&all, mode);
        let persona = routine.agent_template.as_deref();
        let persona = persona.filter(|_| lineup.features.personas && session.is_none());
        let persona = persona.and_then(|id| personas.iter().find(|persona| persona.id == id));
        Self {
            model: models::label(&lineup.groups(agent, &[]), agent, model),
            agent: agent.clone(),
            mode: mode.map(|mode| (Tint::of_mode(&mode.id), mode.label.clone())),
            persona: persona.map(|persona| format!("{} {}", persona.icon, persona.name)),
            folder: folder.to_owned(),
            session,
        }
    }
}

/// The colours of a small sign.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Neutral,
    Blue,
    Purple,
    Orange,
    Yellow,
}

impl Tint {
    fn of_mode(mode: &str) -> Self {
        match mode {
            "bypassPermissions" | "auto" => Self::Yellow,
            "plan" => Self::Blue,
            _ => Self::Neutral,
        }
    }

    /// Its ground, and its words.
    fn colors(self, palette: Palette) -> [Hsla; 2] {
        let (ground, shown, text) = match self {
            Self::Neutral => return [filled(palette), palette.low()],
            Self::Blue => (0x3b_82_f6, 0.12, GOES_ON),
            Self::Purple => (0xa8_55_f7, 0.12, 0xc4_b5_fd),
            Self::Orange => (0xfb_92_3c, 0.12, UNEASY),
            Self::Yellow => (NEEDS_USER, 0.14, NEEDS_USER),
        };
        let ground: Hsla = gpui::rgb(ground).into();
        [ground.opacity(shown), gpui::rgb(text).into()]
    }
}

/// A small sign, to put its words into.
fn sign(tint: Tint, palette: Palette) -> Div {
    let [ground, text] = tint.colors(palette);
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .py(px(1.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(ground)
        .text_size(px(10.0))
        .line_height(px(15.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
}

/// A small sign that says `text`.
pub fn chip(tint: Tint, text: impl Into<SharedString>, palette: Palette) -> Div {
    sign(tint, palette).flex_none().child(label(text))
}

/// The signs under a routine's name.
pub fn chips(routine: &Routine, facts: &Facts, scene: &Scene) -> Div {
    let palette = scene.palette;
    let runs = scene.book.live_run(&routine.id).map(|run| {
        if run.needs_user {
            return chip(Tint::Yellow, run.status_label().to_owned(), palette);
        }
        sign(Tint::Blue, palette)
            .flex_none()
            .child(loader(9.0, gpui::rgb(GOES_ON).into()))
            .child(label("Running"))
    });
    let paused = (!routine.is_enabled).then(|| chip(Tint::Orange, "Paused", palette));
    let works_in = match routine.target {
        Target::New => chip(Tint::Blue, "New session", palette),
        Target::Resume => chip(Tint::Purple, "Resume session", palette),
    };
    let mode = facts.mode.clone();
    let mode = mode.map(|(tint, mode)| chip(tint, mode, palette));
    let has_worktree = routine.target == Target::New && routine.use_worktree;
    let worktree = has_worktree.then(|| chip(Tint::Neutral, "Worktree", palette));
    let persona = facts.persona.clone();
    let persona = persona.map(|persona| chip(Tint::Neutral, persona, palette));
    div()
        .flex()
        .flex_wrap()
        .gap(px(4.0))
        .children(runs)
        .children(paused)
        .child(works_in)
        .children(mode)
        .children(worktree)
        .children(persona)
}

/// How a run stands. A long reason ends in "…".
pub fn standing(run: &Run, palette: Palette) -> Div {
    let (tint, dot) = match run.status {
        Status::Running if run.needs_user => (Tint::Yellow, NEEDS_USER),
        Status::Running => (Tint::Blue, GOES_ON),
        Status::Ok => (Tint::Neutral, WENT_WELL),
        Status::Error => (Tint::Orange, RED),
    };
    let dot = div()
        .flex_none()
        .size(px(5.0))
        .rounded_full()
        .bg(gpui::rgb(dot));
    let says = label(run.status_label().to_owned()).cut();
    sign(tint, palette)
        .min_w_0()
        .child(dot)
        .child(div().flex().min_w_0().child(says))
}

/// An agent and its model.
pub fn runs_on(facts: &Facts, palette: Palette) -> Div {
    let model = div()
        .flex()
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(label(facts.model.clone()));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .py(px(1.0))
        .pl(px(4.0))
        .pr(px(7.0))
        .rounded(px(4.0))
        .bg(filled(palette))
        .child(logo(facts.agent.clone(), 11.0))
        .child(high(16.5, model, palette))
}

/// Words in capitals.
pub fn capitals(text: &str, size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(label(text.to_uppercase()).spacing(0.08))
}

/// The dot between two things.
pub fn between(palette: Palette) -> Div {
    div()
        .flex_none()
        .text_color(palette.ghost().opacity(0.5))
        .child(label("·"))
}

/// A figure, with what it is over it.
pub fn stat(name: &str, value: impl IntoElement, palette: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .min_w_0()
        .child(high(14.25, capitals(name, 9.5, palette.ghost()), palette))
        .child(div().min_w_0().child(value))
}

/// A figure's number and what is said of it, on one line.
pub fn figure(
    number: impl Into<SharedString>,
    size: f32,
    color: Hsla,
    more: impl Into<SharedString>,
    palette: Palette,
) -> Div {
    // GPUI doesn't know the baselines of these: what is smaller goes lower by
    // as much as it is.
    let lower = (0.355 * (size - 10.0)).floor();
    let line = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .text_size(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(label(number).tabular()),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .relative()
                .top(px(lower))
                .text_size(px(10.0))
                .text_color(palette.ghost())
                .child(label(more).cut()),
        );
    high(1.5 * size, line, palette)
}

/// When a routine runs next, as a figure this large.
pub fn next_run(routine: &Routine, size: f32, scene: &Scene, cx: &App) -> Div {
    let palette = scene.palette;
    let lower = if size < 12.0 { 1.0 } else { 0.0 };
    let next = div()
        .flex()
        .min_w_0()
        .relative()
        .top(px(lower))
        .font_family(mono(cx))
        .text_size(px(size))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(label(scene.next(routine)).cut());
    high(19.5, next, palette)
}

/// The colour of a share of runs that went well.
pub fn success_color(share: Option<usize>, palette: Palette) -> Hsla {
    match share {
        None => palette.dim(),
        Some(80..) => gpui::rgb(WENT_WELL).into(),
        Some(50..) => gpui::rgb(UNEASY).into(),
        Some(_) => gpui::rgb(RED).into(),
    }
}

/// When a routine runs, after a badge that says whether a clock starts it.
pub fn runs_when(routine: &Routine, room: f32, palette: Palette, cx: &App) -> Div {
    /// How wide the longer badge is, with the gap after it.
    const BADGE: f32 = 66.0;
    let (tint, kind) = match routine.schedule {
        Schedule::Manual => (Tint::Purple, "EVENT"),
        _ => (Tint::Blue, "SCHEDULE"),
    };
    let [ground, text] = tint.colors(palette);
    let badge = div()
        .flex()
        .flex_none()
        .py(px(1.0))
        .px(px(6.0))
        .rounded(px(3.0))
        .bg(ground)
        .font_family(mono(cx))
        .text_size(px(9.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text)
        .child(high(13.5, label(kind).spacing(0.06), palette));
    let when = labels::schedule(routine.schedule, &routine.schedule_time);
    let when = div()
        .flex_1()
        .min_w_0()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(paragraph(when).in_room_of(room - BADGE));
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(badge)
        .child(when)
}

/// The mark of what can be stopped.
pub fn stop_mark(size: f32) -> impl IntoElement {
    /// Lucide's square, filled and without its line.
    const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="2" fill="#000"/></svg>"##;
    canvas(
        |_, _, _| (),
        |bounds, (), window, cx| {
            let unit = TransformationMatrix::unit();
            let name = "routines/stop".into();
            paint_svg(bounds, name, Some(SQUARE), unit, window, cx);
        },
    )
    .flex_none()
    .size(px(size))
}

/// A small button of a row or a card. `color` is that of its mark, where it
/// stays the same.
pub fn row_button(
    key: &'static str,
    title: &'static str,
    mark: impl IntoElement,
    color: Option<Hsla>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let tone = |text, fill: Hsla| Tone {
        text: color.unwrap_or(text),
        fill,
        edge: gpui::transparent_black(),
    };
    let skin = Skin {
        tones: Tones {
            rest: tone(palette.dim(), filled(palette).opacity(0.0)),
            hovered: tone(palette.high(), filled(palette)),
        },
        radius: 5.0,
        has_border: false,
        fades: QUICK,
    };
    titled(button(key, skin, true, window, cx), title)
        .aria_label(title)
        .size(px(22.0))
        .child(mark)
}

/// Buttons that show only while the pointer is over what they belong to, or as
/// much as `rest` says.
pub fn dimmed(buttons: Div, is_over: bool, rest: f32, window: &mut Window, cx: &mut App) -> Div {
    const DIMS: Duration = Duration::from_millis(100);
    let shown = if is_over { 1.0 } else { rest };
    let along = over(DIMS, fleetify_tokens::motion::easing::EASE);
    buttons.opacity(transition("shown", shown, along, window, cx))
}

/// The look of a button with words.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    Filled,
    Outlined,
    /// For what takes something away, or stops it.
    Red,
}

impl Pill {
    fn skin(self, palette: Palette) -> Skin {
        const RADIUS: f32 = 7.0;
        let red: Hsla = gpui::rgb(RED).into();
        let (text, fill, line) = match self {
            Self::Filled => (palette.high(), Some(filled(palette)), edge(palette)),
            Self::Outlined => (palette.med(), None, edge(palette)),
            Self::Red => (red, None, red.opacity(0.25)),
        };
        match fill {
            Some(fill) => Skin::still(fill, Some(text), Some(line), RADIUS),
            None => Skin::still(text, None, Some(line), RADIUS),
        }
    }

    /// The button. Its mark comes first, and then what it says.
    pub fn button(
        self,
        name: &'static str,
        mark: Option<AnyElement>,
        palette: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.keyed(name, (name, mark), palette, window, cx)
    }

    /// The same for one whose name changes. It keeps the keyboard then.
    pub fn keyed(
        self,
        key: &'static str,
        (name, mark): (&'static str, Option<AnyElement>),
        palette: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let button = button(key, self.skin(palette), true, window, cx).aria_label(name);
        let button = pilled(button).children(mark);
        words(button, name, 11.5, FontWeight::MEDIUM)
    }

    /// The same for one that can't be pressed unless it `is_enabled`.
    pub fn offered(
        self,
        name: &'static str,
        is_enabled: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let button = pilled(button(name, self.skin(palette), is_enabled, window, cx));
        words(button, name, 11.5, FontWeight::MEDIUM)
            .when(!is_enabled, |button| button.opacity(0.4))
    }

    /// The same for something red that lights up under the pointer.
    pub fn lit(
        name: &'static str,
        mark: Icon,
        palette: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let mut skin = Self::Red.skin(palette);
        let red: Hsla = gpui::rgb(RED).into();
        skin.tones.rest.fill = red.opacity(0.0);
        skin.tones.hovered.fill = red.opacity(0.08);
        skin.fades = QUICK;
        let button = pilled(button(name, skin, true, window, cx)).child(icon(mark, 11.0));
        words(button, name, 11.5, FontWeight::MEDIUM)
    }
}

fn pilled(button: Stateful<Div>) -> Stateful<Div> {
    button.h(px(26.0)).px(px(10.0)).gap(px(5.0))
}

/// Words in a text that lead somewhere.
pub fn leads(
    name: impl Into<SharedString>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = name.into();
    let skin = Skin::still(palette.high(), None, None, 2.0);
    let link = button(name.clone(), skin, true, window, cx).gap(px(4.0));
    words(link, name, 11.5, FontWeight::MEDIUM)
}

/// The button that leads back.
pub fn back(
    name: impl Into<SharedString>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = name.into();
    let skin = Skin::quiet(palette.med(), false, 5.0, palette);
    // One button wherever it leads, so that it keeps the keyboard.
    let back = button("back", skin, true, window, cx)
        .aria_label(name.clone())
        .min_w_0()
        .gap(px(6.0))
        .py(px(5.0))
        .pl(px(6.0))
        .pr(px(8.0))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(Icon::ArrowLeft, 13.0));
    back.child(div().flex().min_w_0().child(label(name).cut()))
}

/// The place of [`back`] over a page.
pub fn over_page(back: Stateful<Div>) -> Div {
    div().flex().mb(px(14.0)).child(back)
}

/// One of a few words to choose from.
pub struct Choice {
    pub name: &'static str,
    pub is_on: bool,
    /// How many there are of it.
    pub count: Option<usize>,
}

/// A few words to choose from, in a frame. `pick` gets the place of the one that
/// is pressed.
pub fn choices<V: 'static>(
    all: impl IntoIterator<Item = Choice>,
    [y, x]: [f32; 2],
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<V>,
    pick: fn(&mut V, usize, &mut Context<V>),
) -> Div {
    const RADIUS: f32 = 5.0;
    let all = all.into_iter().enumerate().map(|(nth, choice)| {
        let tone = |text, fill| Tone {
            text,
            fill,
            edge: gpui::transparent_black(),
        };
        let on = tone(palette.high(), filled(palette));
        let off = filled(palette).opacity(0.0);
        let tones = if choice.is_on {
            Tones::steady(on)
        } else {
            Tones {
                rest: tone(palette.low(), off),
                hovered: tone(palette.high(), off),
            }
        };
        let skin = Skin {
            tones,
            radius: RADIUS,
            has_border: false,
            fades: QUICK,
        };
        let weight = if choice.is_on {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        };
        let count = choice.count.map(|count| {
            let color = if choice.is_on {
                palette.dim()
            } else {
                palette.ghost()
            };
            div()
                .flex()
                .font_family(mono(cx))
                .text_size(px(10.0))
                .line_height(relative(1.0))
                .text_color(color)
                .child(label(count.to_string()))
        });
        let button = button(choice.name, skin, true, window, cx)
            .aria_selected(choice.is_on)
            .gap(px(6.0))
            .py(px(y))
            .px(px(x));
        words(button, choice.name, 11.5, weight)
            .children(count)
            .on_click(cx.listener(move |this, _, _, cx| pick(this, nth, cx)))
    });
    let all: Vec<_> = all.collect();
    let frame = div()
        .flex()
        .gap(px(1.0))
        .p(px(2.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(edge(palette))
        .bg(surface(palette))
        .children(all);
    div().flex().child(frame)
}

/// The surface of a part of a page, which has `y` and `x` around what is in it.
pub fn panel([y, x]: [f32; 2], palette: Palette) -> Div {
    card(palette).py(px(y)).px(px(x))
}

/// What a panel is called, and what is at the other end of that line.
pub fn panel_head(title: &str, right: Option<AnyElement>, palette: Palette) -> Div {
    let line = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(high(15.75, capitals(title, 10.5, palette.ghost()), palette))
        .children(right);
    div().mb(px(10.0)).child(line)
}

/// What is at the end of a panel's head.
pub fn aside(text: impl Into<SharedString>, palette: Palette) -> Div {
    let text = div()
        .flex()
        .text_size(px(10.5))
        .text_color(palette.ghost())
        .child(label(text));
    high(15.75, text, palette)
}

/// A line of a panel: what it is, and the value.
pub fn fact(
    name: &str,
    value: impl Into<SharedString>,
    mark: Option<AnyElement>,
    is_mono: bool,
    palette: Palette,
    cx: &App,
) -> Div {
    let name = div()
        .flex()
        .flex_none()
        .text_size(px(11.0))
        .text_color(palette.dim())
        .child(label(name.to_owned()));
    let value = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .min_w_0()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .when(is_mono, |value| value.font_family(mono(cx)))
        .children(mark)
        .child(div().flex().min_w_0().child(label(value).cut()));
    let line = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(name)
        .child(value);
    high(17.25, line, palette)
}

/// A round mark over what is said of an empty part.
pub fn round_mark(mark: f32, across: f32, palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(across))
        .rounded_full()
        .border_1()
        .border_color(edge(palette))
        .bg(crate::plugins::kit::ground(palette))
        .text_color(palette.ghost())
        .child(icon(Icon::ClockFour, mark))
}

/// The field that a list is searched with. The view reads what is written in it
/// as it is drawn.
pub fn search<V: 'static>(
    query: &Entity<InputState>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Div {
    let has_query = !query.read(cx).value().is_empty();
    let clear = has_query.then(|| {
        let query = query.clone();
        let skin = Skin::still(palette.ghost(), None, None, 2.0);
        button("Clear the search", skin, true, window, cx)
            .child(icon(Icon::X, 12.0))
            .on_click(cx.listener(move |_, _, window, cx| {
                query.update(cx, |query, cx| {
                    query.set_value("", window, cx);
                    query.focus(window, cx);
                });
                cx.notify();
            }))
    });
    let field = hinted(query, palette.high().opacity(0.5), palette, cx);
    let query = query.clone();
    div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .py(px(5.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .text_color(palette.ghost())
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            query.update(cx, |query, cx| query.focus(window, cx));
        })
        .child(icon(Icon::Search, 12.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.5))
                .text_color(palette.high())
                .child(field),
        )
        .children(clear)
}

/// How wide the columns of a grid are over `room`, each given as the least it
/// has and its part of the rest: CSS's `minmax(170px, 1.5fr)`.
pub fn columns<const N: usize>(room: f32, all: [(f32, f32); N]) -> [f32; N] {
    let mut is_least = [false; N];
    loop {
        let of = |kept: bool| (0..N).filter(move |nth| is_least[*nth] == kept);
        let taken: f32 = of(true).map(|nth| all[nth].0).sum();
        let parts: f32 = of(false).map(|nth| all[nth].1).sum();
        let part = (room - taken).max(0.0) / parts.max(f32::EPSILON);
        let short = of(false).find(|nth| all[*nth].1 * part < all[*nth].0);
        match short {
            Some(nth) => is_least[nth] = true,
            None => {
                return std::array::from_fn(|nth| {
                    if is_least[nth] {
                        all[nth].0
                    } else {
                        all[nth].1 * part
                    }
                })
            }
        }
    }
}

/// How many columns of at least `least` fit over `room`:
/// `repeat(auto-fill, minmax(280px, 1fr))`.
pub fn fitting(room: f32, least: f32, gap: f32) -> u16 {
    ((room + gap) / (least + gap)).floor().max(1.0) as u16
}
