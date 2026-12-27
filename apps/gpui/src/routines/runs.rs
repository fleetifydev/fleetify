//! The runs, in the log and by routine (`LogsPanel`, `AllRunsPanel`, `RunRow`).

use std::sync::Arc;
use std::time::Duration;

use fleetify_viewmodel::routines::{labels, Outcome, Run, Status, Target};
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, ElementId, FontWeight, SharedString,
    Window,
};

use super::card::LATEST;
use super::kit::{between, chip, dimmed, row_button, standing, stop_mark, Scene, Tint};
use super::list::empty;
use super::RoutinesPage;
use crate::assets::{mono, Icon};
use crate::plugins::kit::{edge, surface};
use crate::settings::parts::{strong_line, RED};
use crate::state::AppState;
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

impl RoutinesPage {
    /// Every run, the newest first.
    pub(super) fn log(
        &self,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const ABOUT: &str = "Each routine execution shows up here with its status, assistant \
                             summary, and a link into the run that produced it.";
        if scene.book.runs.is_empty() {
            return empty("No logs yet.", ABOUT, scene.palette);
        }
        let rows = scene.book.runs.iter();
        let rows = rows.map(|run| self.logged(run, room, scene, window, cx));
        let rows: Vec<_> = rows.collect();
        div().flex().flex_col().gap(px(6.0)).children(rows)
    }

    /// The latest runs of each routine.
    pub(super) fn all_runs(
        &self,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const ABOUT: &str = "Create or trigger a routine — its runs will accumulate here.";
        let palette = scene.palette;
        if scene.book.runs.is_empty() {
            return empty("No runs yet.", ABOUT, palette);
        }
        let mut groups = Vec::new();
        for routine in &scene.book.routines {
            let runs: Vec<_> = scene.book.runs_of(&routine.id).take(LATEST).collect();
            if runs.is_empty() {
                continue;
            }
            let of = |status| runs.iter().filter(|run| run.status == status).count();
            let count = |tint, status, name: &str| {
                let count = of(status);
                (count > 0).then(|| chip(tint, format!("{count} {name}"), palette))
            };
            let name = div()
                .flex()
                .min_w_0()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label(routine.name.clone()).cut());
            let recent = div()
                .flex()
                .flex_none()
                .font_family(mono(cx))
                .text_size(px(10.5))
                .text_color(palette.ghost())
                .child(label(format!("{} recent", runs.len())));
            let agent = agent_of(&routine.id, scene, self.state.read(cx));
            let head = div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .mb(px(8.0))
                .pb(px(6.0))
                .children(agent.map(|agent| logo(agent, 13.0)))
                .child(high(19.5, name, palette).min_w_0())
                .child(recent)
                .child(div().flex_1())
                .children(count(Tint::Blue, Status::Running, "running"))
                .children(count(Tint::Neutral, Status::Ok, "ok"))
                .children(count(Tint::Orange, Status::Error, "failed"));
            let rows = runs.iter();
            let rows = rows.map(|run| self.logged(run, room, scene, window, cx));
            let rows: Vec<_> = rows.collect();
            let rows = div().flex().flex_col().gap(px(6.0)).children(rows);
            groups.push(div().child(head).child(rows));
        }
        div().flex().flex_col().gap(px(22.0)).children(groups)
    }

    /// A run, with the routine that it is of.
    fn logged(
        &self,
        run: &Arc<Run>,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const FADES: Duration = Duration::from_millis(80);
        const RADIUS: f32 = 8.0;
        let palette = scene.palette;
        let routine = scene.book.routine(&run.routine_id);
        let name = routine.map(|routine| routine.name.clone());
        let name: SharedString = name.unwrap_or_default().into();
        let agent = agent_of(&run.routine_id, scene, self.state.read(cx));
        let id = ElementId::Name(run.id.clone().into());
        let row = window.with_id(id.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let fill = if hover.is_on(cx) {
                palette.srf()
            } else {
                surface(palette)
            };
            let fill = faded("fill", fill, FADES, window, cx);
            let focus = own_focus("focus", window, cx);
            let ring = own_ring(is_ringed(&focus, window, cx), RADIUS, 1.0);
            let title = div()
                .flex()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label(name.clone()).cut());
            let took = run
                .took()
                .map(|took| format!("{} · ", labels::duration(took)));
            let when = took.unwrap_or_default() + &scene.past(run.started_at);
            let when = div()
                .flex()
                .flex_none()
                .font_family(mono(cx))
                .text_size(px(10.5))
                .text_color(palette.ghost())
                .child(label(when));
            let beside = if agent.is_some() { 21.0 } else { 0.0 };
            let told = run.outcome.as_ref();
            let told = told.map(|told| {
                let room = room - 26.0 - beside;
                told_of(told, [7.0, 5.0], 3, room, palette).pl(px(beside))
            });
            let head = div()
                .flex()
                .items_center()
                .gap(px(9.0))
                .children(agent.map(|agent| logo(agent, 12.0)))
                .child(title)
                .child(standing(run, palette))
                .child(when)
                .child(self.run_buttons(run, &hover, scene, window, cx).ml(px(4.0)));
            let run = run.id.clone();
            pressable("run", name)
                .track_focus(&focus)
                .relative()
                .flex_col()
                .items_stretch()
                .py(px(10.0))
                .px(px(12.0))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(edge(palette))
                .bg(fill)
                .on_hover(hover.listen())
                .on_click(cx.listener(move |this, _, _, cx| this.open_run(&run, cx)))
                .children(ring)
                .child(head)
                .children(told)
        });
        div().id(id).child(row).into_any_element()
    }

    /// The same on the page of its routine.
    pub(super) fn recent(
        &self,
        run: &Arc<Run>,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const FADES: Duration = Duration::from_millis(100);
        const RADIUS: f32 = 8.0;
        let palette = scene.palette;
        let id = ElementId::Name(run.id.clone().into());
        let row = window.with_id(id.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let line = if hover.is_on(cx) {
                strong_line(palette)
            } else {
                edge(palette)
            };
            let line = faded("edge", line, FADES, window, cx);
            let focus = own_focus("focus", window, cx);
            let ring = own_ring(is_ringed(&focus, window, cx), RADIUS, 1.0);
            let mark = match run.status {
                Status::Running => loader(11.0, palette.ghost()).into_any_element(),
                Status::Ok => icon(Icon::CircleCheck, 11.0).into_any_element(),
                Status::Error => icon(Icon::CircleAlert, 11.0).into_any_element(),
            };
            let mark = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.0))
                .text_color(palette.ghost())
                .child(mark);
            let stands = div()
                .flex()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label(run.status_label().to_owned()).spacing(-0.005).cut());
            let took = run.took().map(|took| {
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(label(labels::duration(took)).tabular())
                    .child(between(palette))
            });
            let when = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .font_family(mono(cx))
                .text_size(px(10.5))
                .text_color(palette.ghost())
                .children(took)
                .child(label(scene.past(run.started_at)).tabular());
            let told = run.outcome.as_ref();
            let told = told.map(|told| told_of(told, [8.0, 6.0], 2, room - 22.0, palette));
            let head = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(mark)
                .child(stands)
                .child(when)
                .child(self.run_buttons(run, &hover, scene, window, cx).ml(px(2.0)));
            let name = run.status_label().to_owned();
            let run = run.id.clone();
            pressable("run", name)
                .track_focus(&focus)
                .relative()
                .flex_col()
                .items_stretch()
                .p(px(10.0))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(line)
                .bg(surface(palette))
                .on_hover(hover.listen())
                .on_click(cx.listener(move |this, _, _, cx| this.open_run(&run, cx)))
                .children(ring)
                .child(head)
                .children(told)
        });
        div().id(id).child(row).into_any_element()
    }

    /// What can be done with a run, while the pointer is over it or the
    /// keyboard is on one of these.
    fn run_buttons(
        &self,
        run: &Arc<Run>,
        hover: &Hover,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let palette = scene.palette;
        let stop = run.is_running().then(|| {
            let run = run.id.clone();
            row_button(
                "stop",
                "Stop run",
                stop_mark(10.0),
                Some(gpui::rgb(RED).into()),
                palette,
                window,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.routines.stop_run(&run);
            }))
        });
        let id = run.id.clone();
        let delete = row_button(
            "delete",
            "Delete run",
            icon(Icon::Trash2, 10.0),
            None,
            palette,
            window,
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.routines.delete_run(&id);
        }));
        let buttons = div()
            .flex()
            .flex_none()
            .gap(px(2.0))
            .children(stop)
            .child(delete);
        div()
            .id("buttons")
            .flex_none()
            .child(dimmed(buttons, hover.is_on(cx), 0.0, window, cx))
    }
}

/// The agent that a routine's runs are of, unless its session is gone.
fn agent_of(routine_id: &str, scene: &Scene, state: &AppState) -> Option<String> {
    let routine = scene.book.routine(routine_id)?;
    match routine.target {
        Target::New => Some(routine.provider.clone()),
        Target::Resume => {
            let session = state.session_row(routine.resume_session_id.as_ref()?)?;
            Some(session.tool.clone())
        }
    }
}

/// What a run's agent said last, in up to `lines` over `room`, each part so far
/// below the one before.
fn told_of(
    told: &Outcome,
    [above, between_them]: [f32; 2],
    lines: usize,
    room: f32,
    palette: crate::theme::Palette,
) -> Div {
    let text = (!told.text.is_empty()).then(|| {
        div()
            .mt(px(above))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(palette.low())
            .child(paragraph(told.text.clone()).in_room_of(room).most(lines))
    });
    let tools = (told.tools > 0).then(|| {
        let plural = if told.tools == 1 { "" } else { "s" };
        let thought = if told.has_thought { " · reasoned" } else { "" };
        let tools = format!("{} tool call{plural}{thought}", told.tools);
        let tools = div()
            .flex()
            .text_size(px(10.5))
            .text_color(palette.ghost())
            .child(label(tools));
        high(15.75, tools, palette).mt(px(between_them))
    });
    div().children(text).children(tools)
}
