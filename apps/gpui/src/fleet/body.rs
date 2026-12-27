//! What an open card shows under its face (`MissionBody` in
//! `fleet/fleet-cards.tsx`). It is part of the map, so all of it is as large as
//! the camera makes it.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::Color;
use fleetify_viewmodel::chat::{Outgoing, StepStatus};
use fleetify_viewmodel::fleet::face::{Kind, Lines};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::unfold::{CLOSES, EASE, FADES, OPENS};
use fleetify_viewmodel::fleet::work::{
    counted, since, Asks, Broke, Came, File, Helped, Helper, Hunk, Item, Reply, Step, Todo, Turn,
    Work, LATEST,
};
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, AvailableSpace, Bounds,
    ClickEvent, ContentMask, Context, Div, Element, ElementId, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, MouseButton, Pixels, SharedString, Stateful, Style,
    TimedTransformation, Transformation, Window,
};
use gpui_base::motion::{transition, MotionReveal};

use super::cards::Cards;
use super::dive::Inside;
use super::questions::Fields;
use super::scene::Scene;
use super::{colored, AMBER, GREEN, RED};
use crate::assets::{mono, system_ui, Icon};
use crate::theme::{cast, hsla, mixed, Palette};
use crate::ui::button::faded;
use crate::ui::icon::icon;
use crate::ui::mark::spinner;
use crate::ui::motion::{over, Hover};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{closed_up, label, paragraph, width_of, written};
use crate::ui::tooltip::titled;

/// The space beside and under the body.
const SIDE: f32 = 10.0;
const HOVERS: Duration = Duration::from_millis(150);
const SENT_FOR: Duration = Duration::from_millis(1500);
/// How long the mark of a turn that goes on takes to fade and come back.
const BREATHES: Duration = Duration::from_millis(1600);
const TURNS: Duration = Duration::from_millis(800);
/// Of a changed line, as much as is drawn.
const LETTERS: usize = 400;

/// What the user opened in a card. Forgotten when the card closes.
#[derive(Default)]
pub struct Look {
    earlier: bool,
    /// The turns that were opened and closed by hand.
    turns: HashMap<String, bool>,
    steps: HashSet<String>,
    replies: HashSet<String>,
    file: Option<String>,
    sent: Option<&'static str>,
    scrolls: HashMap<SharedString, SmoothScroll>,
    pub fields: Fields,
}

/// What the parts of a body are drawn with.
#[derive(Clone)]
pub struct Ink {
    /// Px of the screen for one of the map.
    pub scale: f32,
    pub palette: Palette,
    pub mono: SharedString,
    pub system: SharedString,
    /// Unix milliseconds.
    pub now: i64,
}

impl Ink {
    pub fn new(scale: f32, now: i64, palette: Palette, cx: &App) -> Self {
        Self {
            scale,
            palette,
            mono: mono(cx),
            system: system_ui(cx),
            now,
        }
    }

    pub fn px(&self, length: f32) -> Pixels {
        px(length * self.scale)
    }

    /// A line of 1 px, and never thinner than the screen can show.
    pub fn hairline(&self) -> Pixels {
        px(self.scale.max(1.0 / self.palette.scale))
    }

    /// Text of this `size`, its lines `line` high.
    pub fn text(&self, size: f32, line: f32, color: Hsla) -> Div {
        div()
            .text_size(self.px(size))
            .line_height(self.px(line))
            .text_color(color)
    }

    pub fn mono(&self, size: f32, line: f32, color: Hsla) -> Div {
        self.text(size, line, color).font_family(self.mono.clone())
    }

    fn strong_line(&self) -> Hsla {
        hsla(self.palette.theme.color.border.strong)
    }

    pub fn subtle_line(&self) -> Hsla {
        hsla(self.palette.theme.color.border.subtle)
    }
}

/// Something to press in a card. It has no place in Tab's order, which goes
/// from card to card, and it leaves the keyboard where it is. The map isn't
/// dragged by it.
pub fn press(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Opens and closes a part by its height (`Collapse`).
fn collapse(
    id: &'static str,
    open: bool,
    content: impl FnOnce(&mut Window, &mut Context<Cards>) -> Div,
    window: &mut Window,
    cx: &mut Context<Cards>,
) -> Option<AnyElement> {
    window.with_id(id, |window| {
        let to = if open { 1.0 } else { 0.0 };
        let takes = |ms: f64| Duration::from_secs_f64(ms / 1000.0);
        let turning = takes(if open { OPENS } else { CLOSES });
        let height = transition("height", to, over(turning, EASE), window, cx);
        let shown = transition("shown", to, over(takes(FADES), easing::EASE), window, cx);
        (open || height > 0.0).then(|| {
            // What is measured on its own is only as wide as what is in it,
            // unless it says so.
            let content = div().w_full().opacity(shown).child(content(window, cx));
            MotionReveal::new(id, height, content.into_any_element()).into_any_element()
        })
    })
}

/// A body: as high as it wants to be, of which as much shows as its card is
/// open.
pub struct Under<F> {
    child: AnyElement,
    /// Hears how high it wants to be.
    measured: F,
}

pub fn under<F: Fn(Pixels, &mut Window, &mut App) + 'static>(
    child: impl IntoElement,
    measured: F,
) -> Under<F> {
    Under {
        child: div().w_full().child(child).into_any_element(),
        measured,
    }
}

impl<F: Fn(Pixels, &mut Window, &mut App) + 'static> Element for Under<F> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let room = gpui::size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::MinContent,
        );
        let size = self.child.layout_as_root(room, window, cx);
        (self.measured)(size.height, window, cx);
        if bounds.size.height > px(0.0) {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.child.prepaint_at(bounds.origin, window, cx);
            });
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if bounds.size.height > px(0.0) {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.child.paint(window, cx);
            });
        }
    }
}

// ── Small parts ──

/// What is over a decision or a failure.
fn kicker(title: &str, about: Option<&str>, color: u32, ink: &Ink) -> Div {
    let palette = ink.palette;
    let spaced = |text: &str| label(text.to_uppercase()).spacing(0.12);
    ink.mono(10.0, 11.0, palette.med())
        .flex()
        .items_center()
        .gap(ink.px(7.0))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colored(color))
                .child(spaced(title)),
        )
        .children(about.map(|_| div().text_color(palette.ghost()).child(spaced("·"))))
        .children(about.map(|about| {
            div()
                .flex()
                .min_w_0()
                .font_weight(FontWeight::MEDIUM)
                .child(spaced(about).cut())
        }))
}

fn block(ink: &Ink) -> Div {
    div().flex().flex_col().gap(ink.px(7.0))
}

/// A titled part of the body: what is beside the title, and what is at its
/// right.
fn group(title: &str, count: Option<usize>, end: Option<AnyElement>, ink: &Ink) -> Div {
    let palette = ink.palette;
    let count = count.map(|count| {
        ink.text(11.0, 16.5, palette.ghost())
            .font_weight(FontWeight::MEDIUM)
            .child(label(count.to_string()).tabular())
    });
    let head = div()
        .flex()
        .items_center()
        .gap(ink.px(6.0))
        .pt(ink.px(2.0))
        .px(ink.px(3.0))
        .pb(ink.px(4.0))
        .child(
            ink.text(10.5, 15.75, palette.ghost())
                .font_weight(FontWeight::MEDIUM)
                .child(label(title.to_uppercase()).spacing(0.5 / 10.5)),
        )
        .children(count)
        .children(end.map(|end| div().ml_auto().child(end)));
    div().flex().flex_col().gap(ink.px(1.0)).child(head)
}

fn more(text: String, ink: &Ink) -> Div {
    ink.text(10.5, 15.75, ink.palette.ghost())
        .mt(ink.px(2.0))
        .child(label(text))
}

fn link(id: SharedString, text: String, on_click: OnClick, ink: &Ink) -> Stateful<Div> {
    let palette = ink.palette;
    press(id)
        .flex_none()
        .text_size(ink.px(10.5))
        .line_height(ink.px(15.75))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.dim())
        .hover(|style| style.text_color(palette.high()))
        .on_click(on_click)
        .child(label(text))
}

#[derive(Clone, Copy)]
enum Mark {
    Idle,
    Work,
    Done,
    Failed,
}

/// How a step of the plan or a sub-agent stands (`StateMark`).
fn mark(kind: Mark, across: f32, ring: f32, ink: &Ink) -> AnyElement {
    let palette = ink.palette;
    let (color, sign) = match kind {
        Mark::Work => {
            return spinner(across * ink.scale, 1.7, palette.med()).into_any_element();
        }
        Mark::Idle => (palette.dim(), ""),
        Mark::Done => (palette.dim(), "M5.1 8.35l2 2 3.8-4.2"),
        Mark::Failed => (colored(RED), "M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5"),
    };
    let sign = match sign {
        "" => String::new(),
        sign => format!(
            r##"<path d="{sign}" stroke="#000" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>"##
        ),
    };
    let data = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6.65" stroke="#000" stroke-width="1.7" stroke-opacity="{ring}"/>{sign}</svg>"##
    );
    gpui::svg()
        .data(data.as_bytes())
        .flex_none()
        .size(ink.px(across))
        .text_color(color)
        .into_any_element()
}

fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Read => Icon::FileText,
        Kind::Edit => Icon::Pencil,
        Kind::Run => Icon::SquareTerminal,
        Kind::Search => Icon::Search,
        Kind::Web => Icon::Globe,
        Kind::Agent => Icon::Bot,
        Kind::Plan => Icon::ListChecks,
        Kind::Other => Icon::Wrench,
    }
}

/// "+4 −1"
fn changes(lines: Lines, weight: FontWeight) -> Div {
    let count = |sign: &str, count: u64, color: u32| {
        div()
            .text_color(colored(color))
            .child(label(format!("{sign}{count}")).tabular())
    };
    div()
        .flex()
        .flex_none()
        .font_weight(weight)
        .child(count("+", lines.added, GREEN))
        .child(label(" "))
        .child(count("−", lines.removed, RED))
}

/// A button of a decision (`.fr-btn`).
pub(super) fn button(
    id: &'static str,
    is_primary: bool,
    on_click: OnClick,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = ink.palette;
    let hover = window.with_id(id, |window| Hover::of("hover", window, cx));
    let is_on = hover.is_on(cx);
    let button = press(id)
        .relative()
        .h(ink.px(28.0))
        .px(ink.px(11.0))
        .rounded_full()
        .font_family(ink.system.clone())
        .text_size(ink.px(12.0))
        .line_height(ink.px(12.0))
        .on_hover(hover.listen())
        .on_click(on_click);
    let ring = |color: Hsla| {
        div()
            .absolute()
            .inset_0()
            .rounded_full()
            .border(ink.hairline())
            .border_color(color)
    };
    if !is_primary {
        return button
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .bg(palette.fg(if is_on { 0.1 } else { 0.06 }))
            .child(ring(palette.fg(0.1)))
            .child(label(id).spacing(-0.01));
    }
    let lit = |color: u32| {
        let color = colored(color);
        // `filter: brightness(1.05)`
        if is_on {
            Hsla {
                l: (color.l * 1.05).min(1.0),
                ..color
            }
        } else {
            color
        }
    };
    let (top, bottom) = palette.pick((0xff_ffff, 0xeb_ebef), (0x2c_2c2e, 0x1c_1c1e));
    let light = |strength: f32, down: f32, color: Hsla| gpui::BoxShadow {
        inset: true,
        ..cast(color.opacity(strength), [0.0, down * ink.scale], 0.0, 0.0)
    };
    let (white, black) = (gpui::white(), gpui::black());
    let under = |strength: f32| {
        cast(
            black.opacity(strength),
            [0.0, ink.scale],
            2.0 * ink.scale,
            0.0,
        )
    };
    let shadows = palette.pick(
        vec![
            light(0.9, 1.0, white),
            light(0.07, -1.0, black),
            under(0.35),
        ],
        vec![light(0.14, 1.0, white), under(0.25)],
    );
    button
        .font_weight(FontWeight(590.0))
        .text_color(palette.pick(gpui::rgb(0x0b_0b0c).into(), white))
        .bg(gpui::linear_gradient(
            180.0,
            gpui::linear_color_stop(lit(top), 0.0),
            gpui::linear_color_stop(lit(bottom), 1.0),
        ))
        .shadow(shadows)
        .child(label(id).spacing(-0.01))
}

fn hunk(hunk: &Hunk, ink: &Ink) -> Div {
    let palette = ink.palette;
    let sign = ink.px(12.0);
    let line = |sign_of: &'static str, line: &String| {
        // More of it doesn't fit on a card.
        let line: String = line.chars().take(LETTERS).collect();
        div()
            .flex()
            .px(ink.px(7.0))
            .child(
                div()
                    .flex_none()
                    .w(sign)
                    .text_color(palette.ghost())
                    .child(label(sign_of)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(line.replace('\t', "    ")).cut()),
            )
    };
    let removed = hunk.removed.iter();
    let removed = removed.map(|text| line("−", text).text_color(palette.ghost()));
    let added = hunk.added.iter();
    let added = added.map(|text| {
        line("+", text)
            .bg(palette.high().opacity(0.06))
            .text_color(palette.high())
    });
    ink.mono(10.5, 16.275, palette.med())
        .overflow_hidden()
        .mb(ink.px(5.0))
        .rounded(ink.px(6.0))
        .border(ink.hairline())
        .border_color(ink.subtle_line())
        .children(removed)
        .children(added)
        .children((hunk.more > 0).then(|| {
            div()
                .px(ink.px(7.0))
                .text_color(palette.ghost())
                .child(label(format!("… {} more lines", hunk.more)))
        }))
}

// ── The parts ──

fn goal(goal: &str, width: Pixels, ink: &Ink) -> Div {
    let palette = ink.palette;
    div()
        .flex()
        .flex_col()
        .gap(ink.px(2.0))
        .child(
            ink.text(10.5, 15.75, palette.ghost())
                .child(label("GOAL").spacing(0.04)),
        )
        .child(
            ink.text(12.5, 18.125, palette.high())
                .child(paragraph(goal.to_owned()).within(width).most(2)),
        )
}

fn stats(work: &Work, created_at: &str, ink: &Ink) -> Div {
    let palette = ink.palette;
    let strong = |text: String| {
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(text).tabular())
    };
    let fact = |count: String, rest: String| {
        div()
            .flex()
            .flex_none()
            .child(strong(count))
            .child(label(rest).tabular())
    };
    let named = |count: usize, what: &str| {
        let all = counted(count as u64, what);
        // Its number is told apart.
        all[count.to_string().len()..].to_owned()
    };
    let failed = (work.failed > 0).then(|| {
        div()
            .flex()
            .flex_none()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colored(RED))
                    .child(label(work.failed.to_string()).tabular()),
            )
            .child(label(" failed"))
    });
    let files = (work.files_changed > 0).then(|| {
        let what = format!("{} ", named(work.files_changed, "file"));
        fact(work.files_changed.to_string(), what).child(changes(work.lines, FontWeight::SEMIBOLD))
    });
    let planned = (!work.plan.is_empty()).then(|| {
        let done = format!("{}/{}", work.planned(), work.plan.len());
        fact(done, " planned".to_owned())
    });
    let now = work.doing(ink.now).map(|doing| {
        div()
            .flex()
            .w_full()
            .min_w_0()
            .text_color(palette.med())
            .child(label(closed_up(&doing)).tabular().cut())
    });
    let started = format!("started {} ago", since(created_at, ink.now));
    ink.text(11.5, 17.25, palette.dim())
        .flex()
        .flex_wrap()
        .gap_x(ink.px(12.0))
        .gap_y(ink.px(4.0))
        .child(fact(work.steps.to_string(), named(work.steps, "step")))
        .children(failed)
        .children(files)
        .children(planned)
        .child(div().flex_none().child(label(started).tabular()))
        .children(now)
}

fn plan(work: &Work, width: Pixels, ink: &Ink) -> Option<Div> {
    let palette = ink.palette;
    if work.plan.is_empty() {
        return None;
    }
    let done = format!("{} of {}", work.planned(), work.plan.len());
    let done = ink
        .text(11.0, 16.5, palette.ghost())
        .font_weight(FontWeight::MEDIUM)
        .child(label(done).tabular());
    let room = width - ink.px(6.0 + 6.0 + 11.0 + 8.0);
    let row = |step: &Todo| {
        let (kind, color) = match step {
            Todo { is_done: true, .. } => (Mark::Done, palette.ghost()),
            Todo { is_now: true, .. } => (Mark::Work, palette.high()),
            _ => (Mark::Idle, palette.med()),
        };
        div()
            .flex()
            .items_start()
            .gap(ink.px(8.0))
            .py(ink.px(3.0))
            .px(ink.px(6.0))
            .child(div().mt(ink.px(3.5)).child(mark(kind, 11.0, 0.7, ink)))
            .child(
                ink.text(12.0, 18.0, color)
                    .flex_1()
                    .min_w_0()
                    .when(step.is_done, Styled::line_through)
                    .child(paragraph(step.text.clone()).within(room)),
            )
    };
    let head = group("Plan", None, Some(done.into_any_element()), ink);
    Some(head.children(work.plan.iter().map(row)))
}

fn helpers(work: &Work, ink: &Ink) -> Option<Div> {
    let palette = ink.palette;
    let (shown, hidden) = work.helpers();
    let row = |(nth, helper): (usize, &Helper)| {
        let kind = match helper {
            Helper {
                is_running: true, ..
            } => Mark::Work,
            Helper {
                has_failed: true, ..
            } => Mark::Failed,
            _ => Mark::Done,
        };
        let does = if helper.has_failed {
            let color = palette.theme.color;
            mixed(color.text.secondary, color.error.text, 0.8)
        } else {
            palette.dim()
        };
        div()
            .flex()
            .items_start()
            .gap(ink.px(9.0))
            .py(ink.px(6.0))
            .when(nth > 0, |row| {
                row.border_t(ink.hairline()).border_color(palette.fg(0.05))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(ink.px(14.0))
                    .h(ink.px(18.0))
                    .child(mark(kind, 12.0, 0.5, ink)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(ink.px(1.0))
                    .child(
                        ink.text(12.0, 18.0, palette.high())
                            .flex()
                            .font_weight(FontWeight(550.0))
                            .child(label(helper.name.clone()).cut()),
                    )
                    .child(
                        ink.text(11.0, 16.5, does)
                            .flex()
                            .child(label(helper.does.clone()).cut()),
                    ),
            )
            .child(
                ink.text(10.5, 15.75, palette.ghost())
                    .flex_none()
                    .mt(ink.px(2.0))
                    .child(label(helper.time(ink.now)).tabular()),
            )
    };
    (!shown.is_empty()).then(|| {
        group("Sub-agents", Some(work.subagents.len()), None, ink)
            .children(shown.iter().enumerate().map(row))
            .children((hidden > 0).then(|| more(format!("+{hidden} more"), ink)))
    })
}

/// The line that a step or a reply hangs from its turn by.
fn elbow(height: f32, color: Hsla, ink: &Ink) -> Div {
    div()
        .absolute()
        .left(ink.px(-14.0))
        .top_0()
        .w(ink.px(10.0))
        .h(ink.px(height))
        .rounded_bl(ink.px(7.0))
        .border_l(ink.hairline())
        .border_b(ink.hairline())
        .border_color(color)
}

/// What branches from a turn, or from the step that started a sub-agent.
fn kids(ink: &Ink) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .ml(ink.px(6.0))
        .pt(ink.px(2.0))
        .pb(ink.px(6.0))
        .pl(ink.px(14.0))
        .gap(ink.px(1.0))
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom(ink.px(14.0))
                .w(ink.hairline())
                .bg(ink.strong_line()),
        )
}

/// The row of a step: its icon, what it did and to what.
fn step_row(
    id: ElementId,
    what: (Kind, f32),
    (verb, color): (&str, Hsla),
    target: &str,
    ink: &Ink,
) -> Stateful<Div> {
    let palette = ink.palette;
    let (kind, across) = what;
    div()
        .id(id)
        .flex()
        .items_center()
        .w_full()
        .h(ink.px(27.5))
        .px(ink.px(6.0))
        .gap(ink.px(8.0))
        .rounded(ink.px(6.0))
        .child(
            div()
                .flex_none()
                .text_color(palette.dim())
                .child(icon(kind_icon(kind), across * ink.scale)),
        )
        .child(
            ink.text(13.0, 19.5, color)
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .child(label(verb.to_owned())),
        )
        .child(
            ink.mono(11.5, 17.25, palette.dim())
                .flex()
                .flex_1()
                .min_w_0()
                .child(label(closed_up(target)).cut()),
        )
}

/// The mark of a step that runs.
fn running(ink: &Ink) -> AnyElement {
    let across = 10.0 * ink.scale;
    let ring = |more: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><circle cx="5" cy="5" r="4.5" stroke="#000"{more}/></svg>"##
        )
    };
    let whole = || gpui::svg().absolute().inset_0().size(px(across));
    let color = ink.palette.high();
    // The top side of a round border: a quarter of the ring.
    let side = r#" stroke-dasharray="7.07 28.3" transform="rotate(-135 5 5)""#;
    let turns = TimedTransformation::rotation(TURNS, Transformation::default());
    div()
        .relative()
        .size(px(across))
        .child(
            whole()
                .data(ring("").as_bytes())
                .text_color(color.opacity(0.18)),
        )
        .child(
            whole()
                .data(ring(side).as_bytes())
                .text_color(color.opacity(0.7))
                .with_timed_transformation(turns),
        )
        .into_any_element()
}

/// What shows under a step or a file that was opened.
fn opened(whole: &str, width: Pixels, ink: &Ink) -> Div {
    let palette = ink.palette;
    let whole = (!whole.is_empty()).then(|| {
        ink.mono(11.0, 13.0, palette.med())
            .child(paragraph(closed_up(whole)).within(width))
    });
    div()
        .flex()
        .flex_col()
        .gap(ink.px(5.0))
        .pt(ink.px(4.0))
        .pr(ink.px(6.0))
        .pb(ink.px(8.0))
        .pl(ink.px(26.0))
        .children(whole)
}

fn helped(helped: &Helped, width: Pixels, ink: &Ink) -> Div {
    let line = ink.strong_line();
    let width = width - ink.px(8.0 + 14.0);
    let calls = helped.calls.iter().enumerate().map(|(nth, call)| {
        let row = step_row(
            ("call", nth).into(),
            (call.kind, 11.0),
            (&call.verb, ink.palette.med()),
            &call.target,
            ink,
        );
        div().relative().child(elbow(14.0, line, ink)).child(row)
    });
    let summary = (!helped.summary.is_empty()).then(|| {
        div()
            .relative()
            .py(ink.px(4.0))
            .pl(ink.px(2.0))
            .child(elbow(13.0, line, ink))
            .child(
                ink.text(12.0, 18.0, ink.palette.med())
                    .child(paragraph(closed_up(&helped.summary)).within(width - ink.px(2.0))),
            )
    });
    kids(ink)
        .ml(ink.px(8.0))
        .pb(ink.px(2.0))
        .children(calls)
        .children(summary)
}

/// Shows the last text of what the agent writes right now.
fn writing(text: &str, width: Pixels, ink: &Ink) -> Option<Div> {
    (!text.is_empty()).then(|| {
        div()
            .relative()
            .py(ink.px(4.0))
            .pl(ink.px(2.0))
            .child(elbow(13.0, ink.strong_line(), ink))
            .child(
                ink.text(12.5, 18.75, ink.palette.med())
                    .child(written(text).within(width - ink.px(2.0))),
            )
    })
}

impl Cards {
    /// The body of an open card, `width` px of the screen wide.
    pub(super) fn body(
        &mut self,
        id: &str,
        state: NodeState,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let scene = self.scene.read(cx);
        let work = scene.work(id);
        let created_at = scene
            .stage
            .session(id)
            .map(|session| session.created_at.clone());
        let created_at = created_at.unwrap_or_default();
        let room = width - 2.0 * ink.px(SIDE);
        let first = match state {
            NodeState::Needs => Some(self.decision(id, &work.asks, room, ink, window, cx)),
            NodeState::Failed => Some(self.failure(id, &work.broke, room, ink, window, cx)),
            NodeState::Working | NodeState::Done => None,
        };
        let parts: Vec<AnyElement> = if work.is_loading {
            let loading = ink
                .text(12.0, 18.0, ink.palette.dim())
                .flex()
                .items_center()
                .gap(ink.px(9.0))
                .pt(ink.px(6.0))
                .pb(ink.px(2.0))
                .child(spinner(14.0 * ink.scale, 1.7, ink.palette.dim()))
                .child(label("Loading its work…"));
            vec![loading.into_any_element()]
        } else {
            let plan = plan(&work, room, ink).map(Div::into_any_element);
            let helpers = helpers(&work, ink).map(Div::into_any_element);
            let turns = self.turns(id, &work, room, ink, window, cx);
            let files = self.files(id, &work, room, ink, window, cx);
            [plan, helpers, turns, files]
                .into_iter()
                .flatten()
                .collect()
        };
        let foot = self.foot(id, state, work.is_writing, ink, cx);
        div()
            .flex()
            .flex_col()
            .gap(ink.px(10.0))
            .pt(ink.px(2.0))
            .px(ink.px(SIDE))
            .pb(ink.px(SIDE))
            .children(first)
            .children(work.goal.as_ref().map(|asked| goal(asked, room, ink)))
            .child(stats(&work, &created_at, ink))
            .children(parts)
            .child(foot)
    }

    fn look(&mut self, id: &str) -> &mut Look {
        self.looks.entry(id.to_owned()).or_default()
    }

    /// What a press changes of a card's look.
    fn turns_look(
        id: &str,
        change: impl Fn(&mut Look) + 'static,
        cx: &mut Context<Self>,
    ) -> OnClick {
        let id = id.to_owned();
        Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
            change(this.look(&id));
            cx.notify();
        }))
    }

    /// What a press does with a card's session.
    fn does(
        &self,
        id: &str,
        what: impl Fn(&mut Scene, &str, &mut Context<Scene>) + 'static,
    ) -> OnClick {
        let (scene, id) = (self.scene.clone(), id.to_owned());
        Box::new(move |_, _, cx| scene.update(cx, |scene, cx| what(scene, &id, cx)))
    }

    /// Something that scrolls once it is higher than `most`.
    fn scrolls(
        &mut self,
        id: &str,
        (name, most): (SharedString, f32),
        content: Div,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let scroll = self.look(id).scrolls.entry(name.clone()).or_default();
        let scroll = scroll.clone();
        let scene = self.scene.clone();
        scroll
            .area(name, window, cx)
            .max_h(ink.px(most))
            .on_scroll(move |_, _, cx| {
                scene.update(cx, |scene, _| {
                    let now = scene.stage.now();
                    scene.stage.map.card_scrolled(now);
                });
            })
            .child(content.flex_none())
    }

    fn inset(
        &mut self,
        id: &str,
        text: &str,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = ink.palette;
        let room = width - 2.0 * (ink.px(11.0) + ink.hairline());
        let content = div()
            .child(written(text).within(room))
            .py(ink.px(8.0))
            .px(ink.px(11.0));
        let most = 170.0 - 2.0;
        let area = self.scrolls(id, ("inset".into(), most), content, ink, window, cx);
        let page = palette.theme.color.surface.page;
        ink.mono(11.5, 17.825, palette.high())
            .rounded(ink.px(7.0))
            .border(ink.hairline())
            .border_color(ink.strong_line())
            .bg(mixed(page, Color::rgb(0), 0.3))
            .child(area)
    }

    fn decision(
        &mut self,
        id: &str,
        asks: &Asks,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ink.palette;
        match asks {
            Asks::Permission { request, question } => {
                let command = Some(&request.command).filter(|text| !text.is_empty());
                let command =
                    command.map(|command| self.inset(id, command, width, ink, window, cx));
                let mut answer = |name: &'static str, allow: bool, always: bool| {
                    let (scene, of) = (self.scene.clone(), id.to_owned());
                    let asked = request.id.clone();
                    let answers = move |event: &ClickEvent, _: &mut Window, cx: &mut App| {
                        // The second of a double click would be on the next one.
                        if event.click_count() == 1 {
                            scene.read(cx).permit(&of, &asked, allow, always);
                        }
                    };
                    button(name, always, Box::new(answers), ink, window, cx)
                };
                let mut answers = vec![answer("Deny", false, false), answer("Allow", true, false)];
                if request.can_always_allow {
                    answers.push(answer("Always allow", true, true));
                }
                block(ink)
                    .child(kicker("Permission", Some(&request.tool_name), AMBER, ink))
                    .child(
                        ink.text(13.0, 18.2, palette.high())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(paragraph(question.clone()).spacing(-0.005).within(width)),
                    )
                    .children(command)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(ink.px(6.0))
                            .children(answers),
                    )
                    .into_any_element()
            }
            Asks::Questions(_) => self.questions(id, width, ink, window, cx),
            Asks::Reply(says) => block(ink)
                .child(kicker("Waiting", Some("your reply"), AMBER, ink))
                .child(
                    ink.text(12.5, 18.75, palette.high())
                        .child(written(says).within(width)),
                )
                .into_any_element(),
        }
    }

    fn failure(
        &mut self,
        id: &str,
        broke: &Broke,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = (!broke.target.is_empty()).then(|| {
            ink.mono(12.0, 17.4, ink.palette.high())
                .child(paragraph(closed_up(&broke.target)).within(width).most(2))
        });
        block(ink)
            .child(kicker("Failed", broke.verb.as_deref(), RED, ink))
            .children(target)
            .child(self.inset(id, &broke.why, width, ink, window, cx))
            .into_any_element()
    }

    // ── The timeline ──

    fn turns(
        &mut self,
        id: &str,
        work: &Work,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if work.turns.is_empty() && !work.is_writing {
            return None;
        }
        let shows_all = self.look(id).earlier;
        let count = work.turns.len();
        let earlier = (count > LATEST).then(|| {
            let says = if shows_all {
                "Latest".to_owned()
            } else {
                format!("Earlier ({})", count - LATEST)
            };
            let turn = Self::turns_look(id, |look| look.earlier = !look.earlier, cx);
            link("earlier".into(), says, turn, ink).into_any_element()
        });
        let last = work.turns.last().map(|turn| turn.id.clone());
        let mut turns = div().flex().flex_col().gap(ink.px(2.0));
        for turn in work.shown_turns(shows_all) {
            let is_last = last.as_ref() == Some(&turn.id);
            let writes = work.writes.as_str();
            let writes = (is_last && work.is_writing).then_some(writes);
            turns = turns.child(self.turn(id, turn, is_last, writes, width, ink, window, cx));
        }
        let group = group("Timeline", Some(count), earlier, ink);
        Some(group.child(turns).into_any_element())
    }

    #[expect(clippy::too_many_arguments, reason = "all of it is about one turn")]
    fn turn(
        &mut self,
        id: &str,
        turn: &Turn,
        is_last: bool,
        writes: Option<&str>,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = ink.palette;
        let name = SharedString::from(turn.id.clone());
        let is_open = self.look(id).turns.get(&turn.id).copied();
        let is_open = is_open.unwrap_or(is_last);
        let of = turn.id.clone();
        let flips = Self::turns_look(
            id,
            move |look| {
                look.turns.insert(of.clone(), !is_open);
            },
            cx,
        );
        let (washed, turned) = window.with_id(name.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let strength = if hover.is_on(cx) { 1.0 } else { 0.0 };
            let color = palette.srf();
            let color = faded("wash", color.opacity(strength), HOVERS, window, cx);
            let to = if is_open { 90.0 } else { 0.0 };
            let turning = over(Duration::from_millis(300), EASE);
            (
                (color, hover),
                transition("chevron", to, turning, window, cx),
            )
        });
        let (wash, hover) = washed;
        let edge = match turn {
            Turn {
                has_failed: true, ..
            } => colored(RED),
            Turn { is_live: true, .. } => palette.high().opacity(0.8),
            _ => palette.high().opacity(0.55),
        };
        let node = div()
            .flex_none()
            .ml(ink.px(1.0))
            .size(ink.px(9.0))
            .rounded_full()
            .border(ink.hairline())
            .border_color(edge)
            .bg(hsla(palette.theme.color.surface.page));
        let node = if turn.is_live && !cx.reduce_motion() {
            let breathing = Animation::new(BREATHES).repeat();
            node.with_animation("breathes", breathing, |node, time| {
                let part = 0.5 - 0.5 * (time * std::f32::consts::TAU).cos();
                node.opacity(1.0 - 0.65 * part)
            })
            .into_any_element()
        } else {
            node.into_any_element()
        };
        let note = turn.note();
        let wide = |text: &str, size: f32, family: SharedString| {
            width_of(text, gpui::font(family), size * ink.scale, window)
        };
        let gap = ink.px(8.0);
        let time = turn.time(ink.now);
        let time_width = ink.px(28.0).max(px(wide(&time, 10.5, ink.mono.clone())));
        let note_width = px(wide(&note, 11.0, crate::assets::FAMILY.into()));
        // The mark, the chevron, the padding and the gaps, and the two texts.
        let room = width - ink.px(6.0 + 10.0 + 12.0) - time_width - note_width - 4.0 * gap;
        let note_color = if turn.is_live {
            palette.med()
        } else {
            palette.ghost()
        };
        let head = press("head")
            .w_full()
            .min_h(ink.px(28.0))
            .py(ink.px(4.0))
            .pl(ink.px(2.0))
            .pr(ink.px(4.0))
            .gap(gap)
            .rounded(ink.px(7.0))
            .bg(wash)
            .on_hover(hover.listen())
            .on_click(flips)
            .child(node)
            .child(
                ink.text(12.5, 17.0, palette.high())
                    .flex_1()
                    .min_w_0()
                    .child(paragraph(turn.ask.clone()).within(room).most(2)),
            )
            .child(
                ink.text(11.0, 16.5, note_color)
                    .flex_none()
                    .child(label(note)),
            )
            .child(
                ink.mono(10.5, 15.75, palette.ghost())
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(time_width)
                    .child(label(time).tabular()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(palette.ghost())
                    .child(icon(Icon::ChevronRight, 12.0 * ink.scale).turned(turned)),
            );
        let content = window.with_id(name.clone(), |window| {
            let kids = |window: &mut Window, cx: &mut Context<Self>| {
                self.kids(id, (turn, writes), width, ink, window, cx)
            };
            collapse("kids", is_open, kids, window, cx)
        });
        div().id(name).child(head).children(content)
    }

    fn kids(
        &mut self,
        id: &str,
        (turn, writes): (&Turn, Option<&str>),
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (hidden, items) = turn.shown();
        let width = width - ink.px(6.0 + 14.0);
        let earlier = (hidden > 0).then(|| {
            ink.text(11.0, 16.5, ink.palette.ghost())
                .py(ink.px(3.0))
                .px(ink.px(2.0))
                .child(label(counted(hidden as u64, "earlier step")))
        });
        let mut all = kids(ink).children(earlier);
        for item in items {
            all = all.child(match item {
                Item::Step(step) => self.step(id, step, width, ink, window, cx),
                Item::Reply(reply) => self.reply(id, reply, width, ink, cx),
            });
        }
        all.children(writes.and_then(|text| writing(text, width, ink)))
    }

    fn step(
        &mut self,
        id: &str,
        step: &Step,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = ink.palette;
        let has_failed = step.status == StepStatus::Errored;
        let is_open = self.look(id).steps.contains(&step.id);
        let of = step.id.clone();
        let flips = Self::turns_look(
            id,
            move |look| {
                if !look.steps.remove(&of) {
                    look.steps.insert(of.clone());
                }
            },
            cx,
        );
        let end = match step.status {
            StepStatus::Errored => ink
                .mono(11.0, 16.5, colored(RED))
                .child(label("failed"))
                .into_any_element(),
            StepStatus::Running => running(ink),
            StepStatus::Completed => ink
                .mono(11.0, 16.5, palette.ghost())
                .child(label(step.time()).tabular())
                .into_any_element(),
        };
        let (color, line) = if has_failed {
            (colored(RED), colored(RED).opacity(0.55))
        } else {
            (palette.med(), ink.strong_line())
        };
        let row = step_row(
            "row".into(),
            (step.kind, 12.0),
            (&step.verb, color),
            &step.target,
            ink,
        )
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .hover(|style| style.bg(palette.srf()))
        .on_click(flips)
        .child(div().flex_none().child(end));
        let name = SharedString::from(step.id.clone());
        let out = |window: &mut Window, cx: &mut Context<Self>| {
            let room = width - ink.px(26.0 + 6.0);
            let came = match &step.came {
                Came::Changes(hunks) => div().children(hunks.iter().map(|one| hunk(one, ink))),
                Came::Text(text) => {
                    let name = SharedString::from(format!("output {}", step.id));
                    let content = div()
                        .child(written(text).within(room - 2.0 * ink.px(9.0)))
                        .py(ink.px(7.0))
                        .px(ink.px(9.0));
                    let area = self.scrolls(id, (name, 200.0), content, ink, window, cx);
                    ink.mono(11.0, 16.5, palette.med())
                        .rounded(ink.px(7.0))
                        .bg(hsla(palette.theme.color.surface.card))
                        .child(area)
                }
            };
            opened(&step.whole, room, ink).child(came)
        };
        let out = window.with_id(name.clone(), |window| {
            collapse("out", is_open, out, window, cx)
        });
        let helped = step.helped.as_ref();
        div()
            .id(name)
            .relative()
            .child(elbow(14.0, line, ink))
            .child(row)
            .children(out)
            .children(helped.map(|of| self::helped(of, width, ink)))
    }

    fn reply(
        &mut self,
        id: &str,
        reply: &Reply,
        width: Pixels,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const MOST: usize = 4;
        let width = width - ink.px(2.0);
        let is_whole = self.look(id).replies.contains(&reply.id);
        let line = 18.75;
        let text = written(&reply.text).within(width);
        let text = if is_whole { text } else { text.most(MOST) };
        let of = reply.id.clone();
        let more = reply.is_long.then(|| {
            let flips = Self::turns_look(
                id,
                move |look| {
                    if !look.replies.remove(&of) {
                        look.replies.insert(of.clone());
                    }
                },
                cx,
            );
            let says = if is_whole { "Less" } else { "More" };
            div()
                .flex()
                .mt(ink.px(2.0))
                .child(link("more".into(), says.to_owned(), flips, ink))
        });
        div()
            .id(SharedString::from(format!("reply {}", reply.id)))
            .relative()
            .py(ink.px(4.0))
            .pl(ink.px(2.0))
            .child(elbow(13.0, ink.strong_line(), ink))
            .child(ink.text(12.5, line, ink.palette.med()).child(text))
            .children(more)
    }

    // ── The files, and what else can be done ──

    fn files(
        &mut self,
        id: &str,
        work: &Work,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (shown, hidden) = work.shown_files();
        if shown.is_empty() {
            return None;
        }
        let mut group = group("Files", Some(work.files.len()), None, ink);
        for file in shown {
            group = group.child(self.file(id, file, width, ink, window, cx));
        }
        let more = (hidden > 0).then(|| more(format!("+{hidden} more files"), ink));
        Some(group.children(more).into_any_element())
    }

    fn file(
        &mut self,
        id: &str,
        file: &File,
        width: Pixels,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = ink.palette;
        let is_open = self.look(id).file.as_ref() == Some(&file.path);
        let of = file.path.clone();
        let flips = Self::turns_look(
            id,
            move |look| look.file = (!is_open).then(|| of.clone()),
            cx,
        );
        let row = press("row")
            .w_full()
            .h(ink.px(22.0))
            .px(ink.px(6.0))
            .gap(ink.px(8.0))
            .rounded(ink.px(6.0))
            .when(is_open, |row| row.bg(palette.srf()))
            .hover(|style| style.bg(palette.srf()))
            .on_click(flips)
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::FileText, 12.0 * ink.scale)),
            )
            .child(
                ink.mono(11.5, 14.0, palette.med())
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(file.name.clone()).cut()),
            )
            .child(
                ink.mono(11.0, 13.0, palette.ghost())
                    .flex_none()
                    .child(changes(file.lines, FontWeight::NORMAL)),
            );
        let name = SharedString::from(format!("file {}", file.path));
        let out = |_: &mut Window, _: &mut Context<Self>| {
            let room = width - ink.px(26.0 + 6.0);
            let hunks = file.hunks.iter().map(|one| hunk(one, ink));
            opened(&file.path, room, ink).children(hunks)
        };
        let out = window.with_id(name.clone(), |window| {
            collapse("out", is_open, out, window, cx)
        });
        div()
            .id(name)
            .child(titled(row, file.path.clone()))
            .children(out)
    }

    fn foot(
        &mut self,
        id: &str,
        state: NodeState,
        is_writing: bool,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> Div {
        const FAILED: [(&str, &str); 3] = [
            ("Try again", "Try again."),
            ("Explain the error", "Explain briefly what went wrong."),
            ("Fix it", "Fix the error, then run the checks again."),
        ];
        const DONE: [(&str, &str); 3] = [
            ("Continue", "Continue."),
            (
                "Summarize",
                "Summarize briefly what you did and what is left.",
            ),
            ("Run the tests", "Run the tests and tell me the result."),
        ];
        let palette = ink.palette;
        let sent = self.look(id).sent;
        let quick = |name: &'static str, on_click: OnClick| {
            let is_sent = sent == Some(name);
            let color = if is_sent {
                palette.high()
            } else {
                palette.med()
            };
            press(name)
                .h(ink.px(24.0))
                .px(ink.px(10.0))
                .rounded(ink.px(12.0))
                .border(ink.hairline())
                .border_color(ink.strong_line())
                .text_size(ink.px(13.0))
                .line_height(ink.px(19.5))
                .text_color(color)
                .hover(|style| {
                    style
                        .bg(crate::settings::parts::filled(palette))
                        .text_color(palette.high())
                })
                .on_click(on_click)
                .child(label(if is_sent { "Sent" } else { name }))
        };
        let replies = match state {
            _ if state == NodeState::Working || is_writing => {
                let stops = self.does(id, |scene, id, cx| scene.state.read(cx).stop(id));
                vec![quick("Stop and redirect", stops)]
            }
            NodeState::Failed => FAILED
                .map(|(n, t)| quick(n, self.sends(id, n, t, cx)))
                .into(),
            NodeState::Done => DONE.map(|(n, t)| quick(n, self.sends(id, n, t, cx))).into(),
            NodeState::Needs | NodeState::Working => Vec::new(),
        };
        let (scene, inside) = (self.scene.clone(), Inside::Agent(id.to_owned()));
        let dives = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            scene.update(cx, |scene, cx| scene.dive(inside.clone(), window, cx));
        };
        let dive = press("dive")
            .ml_auto()
            .h(ink.px(26.0))
            .pl(ink.px(12.0))
            .pr(ink.px(10.0))
            .gap(ink.px(7.0))
            .rounded(ink.px(7.0))
            .bg(palette.high())
            .text_size(ink.px(13.0))
            .line_height(ink.px(19.5))
            .text_color(hsla(palette.theme.color.surface.sidebar))
            .hover(|style| style.bg(palette.high().opacity(0.88)))
            .on_click(dives)
            .child(label("Dive in"))
            .child(
                div()
                    .opacity(0.6)
                    .text_size(ink.px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label("↵")),
            );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ink.px(6.0))
            .child(div().flex().flex_wrap().gap(ink.px(5.0)).children(replies))
            .child(titled(dive, "Dive in (Enter)"))
    }

    /// Sends a message to the session, and says so on the button for a moment.
    fn sends(
        &self,
        id: &str,
        name: &'static str,
        text: &'static str,
        cx: &mut Context<Self>,
    ) -> OnClick {
        let id = id.to_owned();
        Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
            let message = Outgoing {
                text: text.to_owned(),
                ..Outgoing::default()
            };
            this.scene.read(cx).send(&id, message);
            this.look(&id).sent = Some(name);
            cx.notify();
            let id = id.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SENT_FOR).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(look) = this.looks.get_mut(&id) {
                        look.sent = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }))
    }
}
