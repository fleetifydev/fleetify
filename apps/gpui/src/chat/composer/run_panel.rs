//! How the next message runs (`chat/run-panel.tsx`): the model by provider,
//! and under it the permissions, the effort and the usage.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::agents::models::{effort_label, step_effort, AUTO};
use fleetify_viewmodel::agents::modes::{is_allowed, Mode, Tone};
use fleetify_viewmodel::agents::{Group, Model};
use gpui::{
    div, prelude::*, px, relative, svg, Animation, AnimationExt as _, AnyElement, Context, Div,
    FontWeight, Hsla, MouseButton, MouseDownEvent, SharedString, Stateful, Task, Window,
};
use gpui_base::motion::{transition, MotionReveal, Transition};

use super::{Composer, Open};
use crate::assets::Icon;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::{over, Hover};
use crate::ui::scroll::SmoothScroll;
use crate::ui::segments::{segments, Segment};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const WIDTH: f32 = 300.0;
/// Where it is: a little before the button that opens it.
const LEFT: f32 = 3.0;
const COMES: Duration = Duration::from_millis(260);
const LEAVES: Duration = Duration::from_millis(120);
/// The room a row's own part has.
const INNER: f32 = WIDTH - 2.0 - 12.0 - 35.0;
/// From how full a context on it offers to compact the chat.
const COMPACTS_FROM: u64 = 20;

const BLUE: u32 = 0x6e_a2_e4;
const AMBER: u32 = 0xe2_ac_48;
const RED: u32 = 0xec_68_68;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    Permissions,
    Effort,
    Usage,
}

/// The panel while it is open.
pub(super) struct RunPanel {
    /// The provider whose models show.
    group: String,
    row: Option<Row>,
    models: SmoothScroll,
    /// Set once it goes, until it is gone.
    leaving: Option<Task<()>>,
}

impl Composer {
    pub(super) fn is_run_panel_open(&self) -> bool {
        matches!(&self.open, Some(Open::Run(panel)) if panel.leaving.is_none())
    }

    pub(super) fn toggle_run_panel(&mut self, cx: &mut Context<Self>) {
        if self.is_run_panel_open() {
            self.leave_run_panel(cx);
        } else {
            self.open_run_panel(cx);
        }
    }

    pub(super) fn open_run_panel(&mut self, cx: &mut Context<Self>) {
        self.open = Some(Open::Run(RunPanel {
            group: self.first_group().unwrap_or_default().to_owned(),
            row: None,
            models: SmoothScroll::default(),
            leaving: None,
        }));
        // There may be agents and models since the app started.
        if let Some(session) = self.choices.session() {
            let folder = session.project_path.clone();
            let state = self.state.read(cx);
            let agents = state.agents.clone();
            state
                .runtime
                .spawn(async move { agents.discover(&folder).await });
        }
        cx.notify();
    }

    pub(super) fn leave_run_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(Open::Run(panel)) = &mut self.open {
            panel.leaving = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LEAVES).await;
                let _ = this.update(cx, |this, cx| {
                    if matches!(&this.open, Some(Open::Run(panel)) if panel.leaving.is_some()) {
                        this.open = None;
                        cx.notify();
                    }
                });
            }));
            cx.notify();
        }
    }

    /// The provider that the session's model is in.
    fn first_group(&self) -> Option<&str> {
        let session = self.choices.session()?;
        let groups = &self.choices.groups;
        if session.tool == AUTO && groups.iter().any(|group| group.id == AUTO) {
            return Some(AUTO);
        }
        let model = session.model_name.as_deref();
        let has = |group: &&Group| group.models.iter().any(|listed| Some(&*listed.id) == model);
        let own = |group: &&Group| group.agent() == session.tool;
        let mut groups = groups.iter();
        let all = || self.choices.groups.iter();
        let found = groups
            .find(|group| own(group) && has(group))
            .or_else(|| all().find(has))
            .or_else(|| all().find(|group| group.id == session.tool))
            .or_else(|| all().next());
        found.map(|group| &*group.id)
    }

    /// Why a provider can't be picked.
    fn lock(&self, group: &Group) -> Option<&'static str> {
        const LINKED: &str = "Started in Claude Code. Start a new session to use another provider.";
        let session = self.choices.session()?;
        let is_own = group.agent() == session.tool;
        (session.is_linked() && !is_own).then_some(LINKED)
    }

    pub(super) fn run_panel(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(Open::Run(panel)) = &self.open else {
            return None;
        };
        let groups = &self.choices.groups;
        let group = groups.iter().find(|group| group.id == panel.group);
        let group = group.or(groups.first());
        let providers: Vec<_> = groups
            .iter()
            .map(|of| {
                let on = group.is_some_and(|group| group.id == of.id);
                self.provider(of, on, palette, window, cx)
            })
            .collect();
        let body = match group {
            Some(group) if group.id != AUTO => self.models(panel, group, palette, window, cx),
            group => {
                let says = group.and_then(|group| group.subtitle.clone());
                let says =
                    says.unwrap_or_else(|| "Picks the best model for each message.".to_owned());
                div()
                    .pt(px(8.0))
                    .px(px(14.0))
                    .pb(px(12.0))
                    .text_size(px(sizes::S12))
                    .text_color(palette.dim())
                    .child(label(says))
                    .into_any_element()
            }
        };
        // Fleet itself runs nothing, so it needs no permissions.
        let is_here = self.hub.is_none();
        let rows = div()
            .border_t_1()
            .border_color(palette.fg(0.07))
            .pt(px(4.0))
            .px(px(6.0))
            .pb(px(6.0))
            .children(
                is_here
                    .then(|| self.permissions(panel, palette, window, cx))
                    .flatten(),
            )
            .children(self.effort_row(panel, palette, window, cx))
            .children(
                is_here
                    .then(|| self.usage(panel, palette, window, cx))
                    .flatten(),
            );
        let shadow = cast(gpui::black().opacity(0.6), [0.0, 18.0], 44.0, -14.0);
        let is_leaving = panel.leaving.is_some();
        let whole = div()
            .id("run-panel")
            .absolute()
            .occlude()
            .left(match &self.hub {
                Some(hub) => hub.panel_left(WIDTH),
                None => px(LEFT),
            })
            .bottom(px(8.0))
            .w(px(WIDTH))
            .rounded(px(12.0))
            .border_1()
            .border_color(palette.fg(0.1))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its own button closes it itself.
                if !this.opener.get().contains(&event.position) && this.is_run_panel_open() {
                    this.leave_run_panel(cx);
                }
            }))
            .child(
                div()
                    .id("providers")
                    .flex()
                    .gap(px(2.0))
                    .pt(px(6.0))
                    .px(px(6.0))
                    .pb(px(4.0))
                    .overflow_x_scroll()
                    .children(providers),
            )
            .child(body)
            .child(rows);
        let moving = if is_leaving {
            Animation::new(LEAVES).with_easing(curve(easing::EASE_IN))
        } else {
            Animation::new(COMES).with_easing(curve(easing::GLIDE))
        };
        let id = if is_leaving { "out" } else { "in" };
        let panel = whole.with_animation(id, moving, move |panel, time| {
            let (seen, below) = if is_leaving {
                (1.0 - time, 4.0 * time)
            } else {
                (time, 6.0 * (1.0 - time))
            };
            panel.opacity(seen).bottom(px(8.0 - below))
        });
        Some(panel.into_any_element())
    }

    fn provider(
        &self,
        group: &Group,
        on: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lock = self.lock(group);
        let is_locked = lock.is_some();
        let id = gpui::ElementId::Name(group.id.clone().into());
        let picked = group.id.clone();
        let shown = group.id.clone();
        window.with_id(id, |window| {
            let quick = Duration::from_millis(150);
            let hover = Hover::of("hover", window, cx);
            let is_lit = on || (hover.is_on(cx) && !is_locked);
            let color = if is_lit {
                palette.high()
            } else {
                palette.low()
            };
            let color = faded("color", color, quick, window, cx);
            let wash = palette.fg(if on { 0.08 } else { 0.0 });
            let wash = faded("wash", wash, quick, window, cx);
            let listen = hover.listen();
            let named = SharedString::from(format!("provider {}", group.id));
            let provider = pressable(named, group.label.clone())
                .flex_none()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(7.0))
                .bg(wash)
                .text_size(px(sizes::S12))
                .text_color(color)
                .child(logo(group.agent().to_owned(), 13.0))
                .child(label(group.label.clone()))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
            if let Some(lock) = lock {
                return titled(provider.opacity(0.4).cursor_not_allowed(), lock);
            }
            provider
                .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                    listen(over, window, cx);
                    if *over {
                        this.show_group(&shown, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if picked == AUTO {
                        this.pick_model(AUTO, AUTO, cx);
                    } else {
                        this.show_group(&picked, cx);
                    }
                }))
        })
    }

    fn show_group(&mut self, group: &str, cx: &mut Context<Self>) {
        if let Some(Open::Run(panel)) = &mut self.open {
            if panel.group != group {
                group.clone_into(&mut panel.group);
                panel.models = SmoothScroll::default();
                cx.notify();
            }
        }
    }

    fn pick_model(&mut self, group: &str, model: &str, cx: &mut Context<Self>) {
        let mut groups = self.choices.groups.iter();
        if let Some(group) = groups.find(|known| known.id == group) {
            self.set_model(group, model, cx);
        }
    }

    fn models(
        &self,
        panel: &RunPanel,
        group: &Group,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lock = self.lock(group);
        let session = self.choices.session();
        let runs = session.filter(|session| session.tool == group.agent());
        let runs = runs.and_then(|session| session.model_name.as_deref());
        let rows: Vec<_> = group
            .models
            .iter()
            .map(|model| {
                let row = ModelRow {
                    group: &group.id,
                    model,
                    on: runs == Some(&*model.id),
                    lock: if model.is_retired {
                        Some("Retired — no longer available")
                    } else {
                        lock
                    },
                };
                model_row(row, palette, window, cx)
            })
            .collect();
        let coming = Animation::new(Duration::from_millis(200)).with_easing(curve(easing::EASE));
        let id = gpui::ElementId::Name(format!("models of {}", group.id).into());
        panel
            .models
            .area("models", window, cx)
            .max_h(px(220.0))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .px(px(6.0))
                    .pb(px(6.0))
                    .children(rows)
                    .with_animation(id, coming, |models, time| {
                        models.opacity(time).top(px(3.0 * (1.0 - time)))
                    }),
            )
            .into_any_element()
    }

    fn permissions(
        &self,
        panel: &RunPanel,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let mode = self.choices.mode()?;
        let bypass = self.choices.bypass_allowed();
        let is_red = |mode: &Mode| mode.tone() == Tone::Red;
        let options = self.choices.modes.iter().map(|option| {
            let is_locked = !is_allowed(&option.id, bypass) && option.id != mode.id;
            let title = if is_locked {
                format!(
                    "{}: turned off. Allow it in Settings → General → Permissions.",
                    option.label
                )
            } else {
                option.label.clone()
            };
            Segment {
                title: Some(title.into()),
                is_locked,
                is_red: is_red(option),
                ..Segment::new(
                    option.id.clone(),
                    option.short().into_owned(),
                    option.id == mode.id,
                )
            }
        });
        let this = cx.weak_entity();
        let state = self.state.clone();
        let picks = segments(
            "modes",
            options.collect(),
            INNER + 4.0,
            palette,
            window,
            cx,
            move |id, is_locked, _, cx| {
                if is_locked {
                    return state.update(cx, |state, cx| state.point_at_bypass(cx));
                }
                let _ = this.update(cx, |this, cx| this.set_mode(id, cx));
            },
        );
        let color = if is_red(mode) {
            gpui::rgb(RED).into()
        } else {
            palette.dim()
        };
        let shown = icon(mode_icon(mode.tone()), 14.0).stroke(1.9);
        let head = RowHead {
            row: Row::Permissions,
            name: "Permissions",
            value: mode.word().into_owned(),
            mark: div().flex_none().text_color(color).child(shown),
        };
        let body = div().child(picks.mx(px(-2.0))).child(
            div()
                .mt(px(6.0))
                .text_size(px(sizes::S11))
                .text_color(palette.dim())
                .child(label("Shift+Tab switches from the message box")),
        );
        Some(row(panel, head, body, palette, window, cx))
    }

    fn effort_row(
        &self,
        panel: &RunPanel,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let levels = &self.choices.efforts;
        if levels.is_empty() {
            return None;
        }
        let effort = self.choices.effort();
        let options = levels.iter().map(|level| {
            let is_on = *level == *effort;
            Segment::new(level.clone(), effort_label(level).to_owned(), is_on)
        });
        let this = cx.weak_entity();
        let picks = segments(
            "efforts",
            options.collect(),
            INNER + 4.0,
            palette,
            window,
            cx,
            move |level, _, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_effort(level, cx));
            },
        );
        let head = RowHead {
            row: Row::Effort,
            name: "Effort",
            value: effort_label(effort).to_owned(),
            mark: div()
                .flex_none()
                .text_color(palette.dim())
                .child(icon(Icon::Gauge, 14.0).stroke(1.9)),
        };
        let body = div().child(picks.mx(px(-2.0)));
        Some(row(panel, head, body, palette, window, cx))
    }

    fn usage(
        &self,
        panel: &RunPanel,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let context = self.context();
        let percent = context.percent();
        if percent == 0 {
            return None;
        }
        let can_compact = percent >= COMPACTS_FROM
            && !self.seen.turn.running
            && self.answering.is_none()
            && !self.is_locked();
        let compact = can_compact.then(|| {
            pressable("compact", "Compact")
                .px(px(4.0))
                .py(px(2.0))
                .my(px(-2.0))
                .mx(px(-4.0))
                .rounded(px(5.0))
                .text_color(palette.high())
                .hover(|compact| compact.bg(palette.fg(0.07)))
                .child(label("Compact"))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.compact(window, cx);
                    this.leave_run_panel(cx);
                }))
        });
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .min_h(px(20.0))
            .text_size(px(sizes::S11_5))
            .text_color(palette.dim())
            .child(label("Usage limits"))
            .children(compact);
        let fill = gpui::rgb(match percent {
            90.. => RED,
            70.. => AMBER,
            _ => BLUE,
        });
        let share = window.with_id("bar", |window| {
            let slides = over(Duration::from_millis(350), easing::EASE);
            transition("share", percent as f32 / 100.0, slides, window, cx)
        });
        let bar = div()
            .h(px(4.0))
            .w_full()
            .rounded(px(2.0))
            .overflow_hidden()
            .bg(palette.fg(0.08))
            .child(div().h_full().w(relative(share)).rounded(px(2.0)).bg(fill));
        let of = format!("{} of {}", tokens(context.used), tokens(context.most));
        let line = div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_color(palette.high())
                    .child(label("Context · this chat").cut()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.0))
                    .text_color(palette.dim())
                    .child(label(of).tabular())
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.low())
                            .child(label(format!("{percent}%")).tabular()),
                    ),
            );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(9.0))
            .pt(px(4.0))
            .text_size(px(sizes::S12))
            .child(head)
            .child(div().flex().flex_col().gap(px(5.0)).child(line).child(bar));
        let head = RowHead {
            row: Row::Usage,
            name: "Usage",
            value: format!("{percent}%"),
            mark: usage_ring(percent, 14.0, palette),
        };
        Some(row(panel, head, body, palette, window, cx))
    }

    /// Changes the effort a step, as the wheel does over the button.
    pub(super) fn turn_effort(&self, up: bool, cx: &mut Context<Self>) {
        let next = step_effort(&self.choices.efforts, self.choices.effort(), up);
        if let Some(next) = next.map(str::to_owned) {
            self.set_effort(&next, cx);
        }
    }
}

fn mode_icon(tone: Tone) -> Icon {
    match tone {
        Tone::Red => Icon::ShieldAlert,
        Tone::Violet => Icon::PencilLine,
        Tone::Teal => Icon::ListChecks,
        Tone::Amber => Icon::Zap,
        Tone::Neutral => Icon::ShieldCheck,
    }
}

struct ModelRow<'a> {
    group: &'a str,
    model: &'a Model,
    on: bool,
    /// Why it can't be picked.
    lock: Option<&'static str>,
}

fn model_row(
    row: ModelRow<'_>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> Stateful<Div> {
    let ModelRow {
        group,
        model,
        on,
        lock,
    } = row;
    let id = gpui::ElementId::Name(model.id.clone().into());
    let quick = Duration::from_millis(120);
    let picked = (group.to_owned(), model.id.clone());
    window.with_id(id, |window| {
        let hover = Hover::of("hover", window, cx);
        let is_lit = hover.is_on(cx) && lock.is_none();
        let color = if on || is_lit {
            palette.high()
        } else {
            palette.med()
        };
        let color = faded("color", color, quick, window, cx);
        let wash = palette.fg(if is_lit { 0.06 } else { 0.0 });
        let wash = faded("wash", wash, quick, window, cx);
        let window_of = model.window.clone().map(|window| {
            div()
                .flex_none()
                .text_size(px(sizes::S11))
                .font_weight(FontWeight::NORMAL)
                .text_color(palette.dim())
                .child(label(window).tabular())
        });
        let check = on.then(|| icon(Icon::Check, 13.0).stroke(2.2));
        let named = SharedString::from(model.id.clone());
        let row = pressable(named, model.label.clone())
            .w_full()
            .gap(px(8.0))
            .min_h(px(30.0))
            .px(px(8.0))
            .rounded(px(7.0))
            .bg(wash)
            .text_size(px(sizes::S12_5))
            .text_color(color)
            .when(on, |row| row.font_weight(FontWeight::MEDIUM))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(model.label.clone()).cut()),
            )
            .children(window_of)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(px(14.0))
                    .text_color(palette.high())
                    .children(check),
            )
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        match lock {
            Some(lock) => titled(row.opacity(0.45).cursor_not_allowed(), lock),
            None => row
                .on_hover(hover.listen())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_model(&picked.0, &picked.1, cx);
                })),
        }
    })
}

struct RowHead {
    row: Row,
    name: &'static str,
    value: String,
    mark: Div,
}

/// A row that opens in place, one at a time.
fn row(
    panel: &RunPanel,
    head: RowHead,
    body: Div,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> Div {
    let is_open = panel.row == Some(head.row);
    let of = head.row;
    let name = head.name;
    window.with_id(name, |window| {
        let to = if is_open { 1.0 } else { 0.0 };
        let hover = Hover::of("hover", window, cx);
        let wash = palette.fg(if hover.is_on(cx) { 0.05 } else { 0.0 });
        let wash = faded("wash", wash, Duration::from_millis(120), window, cx);
        let turns = over(Duration::from_millis(280), easing::GLIDE);
        let turned = transition("turned", to, turns, window, cx);
        let opens = over(Duration::from_millis(300), easing::GLIDE);
        let open = transition("open", to, opens, window, cx);
        let seen = transition("seen", to, fades(is_open), window, cx);
        let head = pressable(name, name)
            .w_full()
            .gap(px(9.0))
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(7.0))
            .bg(wash)
            .text_size(px(sizes::S12_5))
            .text_color(palette.med())
            .on_hover(hover.listen())
            .child(head.mark)
            .child(div().flex_1().child(label(head.name)))
            .child(
                div()
                    .text_color(palette.high())
                    .child(label(head.value).tabular()),
            )
            .child(
                div().flex_none().text_color(palette.dim()).child(
                    icon(Icon::ChevronRight, 13.0)
                        .stroke(2.0)
                        .turned(90.0 * turned),
                ),
            )
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Open::Run(panel)) = &mut this.open {
                    panel.row = (panel.row != Some(of)).then_some(of);
                    cx.notify();
                }
            }));
        let body = body
            .pt(px(2.0))
            .pl(px(31.0))
            .pr(px(4.0))
            .pb(px(8.0))
            .opacity(seen);
        let body = MotionReveal::new("body", open, body.into_any_element());
        div()
            .child(head)
            .child(div().id((name, 0usize)).child(body))
    })
}

/// How a row's part fades: in a little after it opens, out at once.
fn fades(is_open: bool) -> Transition {
    let fade = over(Duration::from_millis(180), easing::EASE);
    if is_open {
        fade.delay(Duration::from_millis(60))
    } else {
        fade
    }
}

/// How full the context is, as a ring `across` px wide.
pub(super) fn usage_ring(percent: u64, across: f32, palette: Palette) -> Div {
    let around = std::f32::consts::TAU * 6.0;
    let ring = |more: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6" stroke="#000" stroke-width="2.2"{more}/></svg>"##
        )
    };
    let filled = around * percent.min(100) as f32 / 100.0;
    let arc = ring(&format!(
        r#" stroke-linecap="round" stroke-dasharray="{filled} {around}" transform="rotate(-90 8 8)""#
    ));
    let color: Hsla = match percent {
        90.. => gpui::rgb(RED).into(),
        70.. => gpui::rgb(AMBER).into(),
        _ => palette.med(),
    };
    let whole = || svg().absolute().inset_0().size(px(across));
    div()
        .relative()
        .flex_none()
        .size(px(across))
        .child(
            whole()
                .data(ring("").as_bytes())
                .text_color(palette.fg(0.16)),
        )
        .child(whole().data(arc.as_bytes()).text_color(color))
}

/// A count of tokens in a few letters: `1.2M`, `45k`.
fn tokens(count: u64) -> String {
    const MILLION: u64 = 1_000_000;
    match count {
        MILLION.. if count.is_multiple_of(MILLION) => format!("{}M", count / MILLION),
        MILLION.. => format!("{:.1}M", count as f64 / MILLION as f64),
        1000.. => format!("{}k", (count + 500) / 1000),
        _ => count.to_string(),
    }
}
