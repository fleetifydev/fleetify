//! A routine in the list (`RoutineTableRow`).

use std::sync::Arc;
use std::time::Duration;

use fleetify_viewmodel::routines::{Routine, Status};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, ElementId, FontWeight, SharedString, Stateful,
    Window,
};

use super::kit::{
    chips, columns, dimmed, figure, next_run, row_button, runs_on, runs_when, stat, stop_mark,
    success_color, Facts, Scene,
};
use super::RoutinesPage;
use crate::assets::{mono, Icon};
use crate::plugins::kit::{edge, surface};
use crate::settings::parts::{line, RED};
use crate::theme::Palette;
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;

const FADES: Duration = Duration::from_millis(100);
/// How many runs a card tells of.
pub const LATEST: usize = 14;

/// A surface to press that lights up under the pointer. What is in it stands
/// below each other.
pub fn lifted(
    name: impl Into<SharedString>,
    radius: f32,
    hover: &Hover,
    palette: Palette,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Stateful<Div> {
    let (fill, line) = if hover.is_on(cx) {
        (palette.srf(), line(palette))
    } else {
        (surface(palette), edge(palette))
    };
    let fill = faded("fill", fill, FADES, window, cx);
    let line = faded("edge", line, FADES, window, cx);
    let focus = own_focus("focus", window, cx);
    let ring = own_ring(is_ringed(&focus, window, cx), radius, 1.0);
    pressable("surface", name)
        .track_focus(&focus)
        .relative()
        .flex_col()
        .items_stretch()
        .rounded(px(radius))
        .border_1()
        .border_color(line)
        .bg(fill)
        .on_hover(hover.listen())
        .children(ring)
}

impl RoutinesPage {
    pub(super) fn card(
        &self,
        routine: &Arc<Routine>,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = ElementId::Name(routine.id.clone().into());
        let card = window.with_id(id.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let facts = Facts::of(routine, &self.personas, self.state.read(cx));
            let buttons = self.card_buttons(routine, scene, window, cx);
            let buttons = dimmed(buttons, hover.is_on(cx), 0.7, window, cx);
            let top = div()
                .flex()
                .items_start()
                .gap(px(12.0))
                .pt(px(12.0))
                .px(px(14.0))
                .pb(px(10.0))
                .child(identity(routine, &facts, scene, cx))
                .child(
                    div()
                        .id("buttons")
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(buttons),
                );
            let id = routine.id.clone();
            lifted(
                routine.name.clone(),
                10.0,
                &hover,
                scene.palette,
                window,
                cx,
            )
            .when(!routine.is_enabled, |card| card.opacity(0.55))
            .on_click(cx.listener(move |this, _, _, cx| this.open(&id, cx)))
            .child(top)
            .child(figures(routine, room - 2.0, scene, cx))
        });
        div().id(id).child(card).into_any_element()
    }

    fn card_buttons(
        &self,
        routine: &Arc<Routine>,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = scene.palette;
        let turn = if routine.is_enabled {
            let mark = stop_mark(10.0).into_any_element();
            ("Pause schedule", mark)
        } else {
            let mark = icon(Icon::Play, 12.0).into_any_element();
            ("Resume schedule", mark)
        };
        let (id, on) = (routine.id.clone(), !routine.is_enabled);
        let turn = row_button("schedule", turn.0, turn.1, None, palette, window, cx).on_click(
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.routines.set_enabled(&id, on);
            }),
        );
        let live = scene.book.live_run(&routine.id).cloned();
        let stop = live.map(|run| {
            row_button(
                "stop",
                "Stop current run",
                stop_mark(10.0),
                Some(gpui::rgb(RED).into()),
                palette,
                window,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.routines.stop_run(&run.id);
            }))
        });
        div()
            .flex()
            .flex_none()
            .gap(px(3.0))
            .child(turn)
            .children(stop)
            .child(self.more(routine, palette, window, cx))
    }
}

/// What a routine is.
fn identity(routine: &Routine, facts: &Facts, scene: &Scene, cx: &gpui::App) -> Div {
    let palette = scene.palette;
    let name = div()
        .flex()
        .min_w_0()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(routine.name.clone()).spacing(-0.005).cut());
    let resumes = facts.session.as_ref();
    let resumes = resumes.map(|session| format!("resumes {}", session.title));
    let folder = Some(folder_name(&facts.folder).to_owned());
    let more: Vec<_> = folder.into_iter().chain(resumes).collect();
    let more: Vec<_> = more.into_iter().filter(|part| !part.is_empty()).collect();
    let more = div()
        .flex()
        .min_w_0()
        .font_family(mono(cx))
        .text_size(px(10.5))
        .text_color(palette.ghost())
        .child(label(more.join(" · ")).cut());
    let about = if routine.description.is_empty() {
        &routine.instructions
    } else {
        &routine.description
    };
    let about: Vec<_> = about.split_whitespace().collect();
    let about = (!about.is_empty()).then(|| {
        let about = div()
            .flex()
            .min_w_0()
            .text_size(px(11.5))
            .text_color(palette.dim())
            .child(label(about.join(" ")).cut());
        high(16.1, about, palette).mt(px(7.0))
    });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(high(16.9, name, palette))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .mt(px(4.0))
                .child(runs_on(facts, palette))
                .child(more),
        )
        .children(about)
        .child(chips(routine, facts, scene).mt(px(8.0)))
}

/// How a routine does, over `room`.
fn figures(routine: &Routine, room: f32, scene: &Scene, cx: &gpui::App) -> Div {
    const BESIDE: f32 = 14.0;
    const COLUMNS: [(f32, f32); 4] = [(170.0, 1.5), (150.0, 1.4), (80.0, 1.0), (110.0, 1.0)];
    let palette = scene.palette;
    let latest: Vec<_> = scene.book.runs_of(&routine.id).take(LATEST).collect();
    let done = latest.iter().filter(|run| !run.is_running()).count();
    let success = scene.book.success(&routine.id, LATEST);
    let runs = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(bars(latest.iter().map(|run| run.status), palette))
        .child(
            div()
                .flex()
                .font_family(mono(cx))
                .text_size(px(10.5))
                .text_color(palette.ghost())
                .child(label(format!("{}/{LATEST}", latest.len()))),
        );
    let share = success.map_or("—".to_owned(), |share| format!("{share}%"));
    let of = match done {
        0 => "no runs".to_owned(),
        1 => "1 run".to_owned(),
        many => format!("{many} runs"),
    };
    let next = next_run(routine, 11.5, scene, cx);
    let [first, second, third, last] = columns(room - 2.0 * BESIDE, COLUMNS);
    let cells = [
        (
            first,
            stat("Schedule", runs_when(routine, first, palette, cx), palette),
        ),
        (
            second,
            stat("Last 14 runs", high(15.75, runs, palette), palette),
        ),
        (
            third,
            stat(
                "Success",
                figure(share, 12.5, success_color(success, palette), of, palette),
                palette,
            ),
        ),
        (last, stat("Next run", next, palette)),
    ];
    div()
        .flex()
        .pt(px(2.0))
        .px(px(BESIDE))
        .pb(px(12.0))
        .children(cells.map(|(width, cell)| cell.flex_none().w(px(width))))
}

/// A bar for each of the latest runs that are over, the newest at the right.
fn bars(latest: impl Iterator<Item = Status>, palette: Palette) -> Div {
    let mut done: Vec<_> = latest.filter(|status| *status != Status::Running).collect();
    done.reverse();
    let bars = (0..LATEST).map(|nth| {
        let bar = div().flex_none().w(px(4.0)).rounded(px(1.0));
        match done.get(nth) {
            Some(Status::Ok) => bar.h(px(14.0)).bg(gpui::rgb(0x22_c5_5e)),
            Some(_) => bar.h(px(14.0)).bg(gpui::rgb(RED)),
            None => bar.h(px(6.0)).bg(line(palette).opacity(0.6)),
        }
    });
    div()
        .flex()
        .flex_none()
        .items_end()
        .gap(px(2.0))
        .h(px(14.0))
        .children(bars)
}
