//! A routine's own page (`RoutineDetail`).

use std::sync::Arc;

use fleetify_client::protocol::Session;
use fleetify_desktop::system::local_offset;
use fleetify_viewmodel::routines::form::last_used;
use fleetify_viewmodel::routines::{labels, upcoming, Routine, Run, Status, Target};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, FontWeight, SharedString, Window,
};

use super::card::LATEST;
use super::kit::{
    aside, back, chip, chips, fact, figure, fitting, next_run, over_page, panel, panel_head,
    round_mark, runs_on, runs_when, stat, stop_mark, success_color, Facts, Pill, Scene, Tint,
};
use super::{RoutinesPage, View};
use crate::assets::{mono, Icon};
use crate::plugins::kit::{button, edge, Skin};
use crate::settings::parts::{filled, Tone, Tones, RED};
use crate::theme::Palette;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::text::{label, paragraph, written};
use crate::ui::tooltip::titled;

/// How wide the column at the right is, and the gap between the panels.
const SIDE: f32 = 300.0;
const GAP: f32 = 14.0;
/// What is around a panel's content.
const AROUND: [f32; 2] = [14.0, 16.0];

impl RoutinesPage {
    pub(super) fn detail(
        &self,
        routine: &Arc<Routine>,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = scene.palette;
        let facts = Facts::of(routine, &self.personas, self.state.read(cx));
        let runs: Vec<_> = scene.book.runs_of(&routine.id).cloned().collect();
        let back = back("Back to Routines", palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.show(View::List, cx)));
        let head = div()
            .flex()
            .items_start()
            .gap(px(GAP))
            .mb(px(14.0))
            .child(identity(routine, room - 362.0, &facts, scene, cx))
            .child(self.actions(routine, palette, window, cx));
        let hero = panel([16.0, 18.0], palette)
            .mb(px(GAP))
            .child(head)
            .child(figures(routine, &runs, room - 38.0, scene, cx));
        let told = instructions(routine, room - SIDE - GAP, palette);
        let works_in = self.works_in(routine, &facts, scene, window, cx);
        let both = div()
            .flex()
            .gap(px(GAP))
            .mb(px(GAP))
            .child(told.flex_1().min_w_0())
            .child(works_in.flex_none().w(px(SIDE)));
        let recent = self.recent_runs(&runs, room - 34.0, scene, window, cx);
        div()
            .child(over_page(back))
            .child(hero)
            .child(both)
            .children(coming_runs(routine, scene, cx))
            .child(recent)
            .into_any_element()
    }

    fn actions(
        &self,
        routine: &Arc<Routine>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let play = || icon(Icon::Play, 11.0).into_any_element();
        let id = routine.id.clone();
        let run = Pill::Filled
            .button("Run now", Some(play()), palette, window, cx)
            .on_click(cx.listener(move |this, _, _, _| this.routines.run(&id)));
        let (name, title, mark) = if routine.is_enabled {
            let mark = stop_mark(9.0).into_any_element();
            ("Pause", "Pause schedule", mark)
        } else {
            ("Resume", "Resume schedule", play())
        };
        let (id, on) = (routine.id.clone(), !routine.is_enabled);
        let turn = Pill::Outlined.keyed("schedule", (name, Some(mark)), palette, window, cx);
        let turn = titled(turn, title)
            .on_click(cx.listener(move |this, _, _, _| this.routines.set_enabled(&id, on)));
        let pencil = icon(Icon::Pencil, 11.0).into_any_element();
        let edited = routine.clone();
        let edit = Pill::Outlined
            .button("Edit", Some(pencil), palette, window, cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.fill_in((*edited).clone(), window, cx);
            }));
        let routine = routine.clone();
        let delete = Pill::lit("Delete", Icon::Trash2, palette, window, cx).on_click(
            cx.listener(move |this, _, window, cx| this.ask_to_delete(&routine, window, cx)),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .child(run)
            .child(turn)
            .child(edit)
            .child(delete)
    }

    /// The session that a routine works in, or the kind that it makes.
    fn works_in(
        &self,
        routine: &Routine,
        facts: &Facts,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = scene.palette;
        let rows = |rows: Vec<Div>| div().flex().flex_col().gap(px(8.0)).children(rows);
        if routine.target == Target::New {
            let agent = self.agent_name(&routine.provider, cx);
            let logo = logo(routine.provider.clone(), 11.0).into_any_element();
            let plain = |name, value: String| fact(name, value, None, false, palette, cx);
            let of_code = |name, value: &str| {
                let is_there = !value.is_empty();
                is_there.then(|| fact(name, value.to_owned(), None, true, palette, cx))
            };
            let mut all = vec![
                fact("Provider", agent, Some(logo), false, palette, cx),
                plain("Model", facts.model.clone()),
            ];
            all.extend(of_code("Project", folder_name(&routine.project_path)));
            all.extend(of_code("Path", &routine.project_path));
            let worktree = if routine.use_worktree { "Yes" } else { "No" };
            all.push(plain("Worktree", worktree.to_owned()));
            all.extend(facts.persona.clone().map(|agent| plain("Agent", agent)));
            return panel(AROUND, palette)
                .child(panel_head("Spawns session", None, palette))
                .child(rows(all));
        }
        let Some(session) = &facts.session else {
            let gone = div()
                .flex()
                .text_size(px(11.5))
                .text_color(gpui::rgb(RED))
                .child(label("Session no longer exists."));
            return panel(AROUND, palette)
                .child(panel_head("Resumes session", None, palette))
                .child(high(17.25, gone, palette));
        };
        let tint = match &*session.status {
            "running" => Tint::Blue,
            "waiting" => Tint::Orange,
            "error" => Tint::Yellow,
            _ => Tint::Neutral,
        };
        let stands = chip(tint, session.status.clone(), palette).into_any_element();
        let mut all = vec![div().child(self.leads_to(session, palette, window, cx))];
        if !session.project_path.is_empty() {
            let folder = folder_name(&session.project_path).to_owned();
            all.push(fact("Project", folder, None, true, palette, cx));
        }
        let agent = self.agent_name(&session.tool, cx);
        let logo = logo(session.tool.clone(), 11.0).into_any_element();
        all.push(fact("Provider", agent, Some(logo), false, palette, cx));
        if let Some(branch) = &session.worktree_branch {
            all.push(fact("Branch", branch.clone(), None, true, palette, cx));
        }
        if let Some(at) = last_used(session) {
            all.push(fact(
                "Last active",
                scene.past(at),
                None,
                false,
                palette,
                cx,
            ));
        }
        panel(AROUND, palette)
            .child(panel_head("Resumes session", Some(stands), palette))
            .child(rows(all))
    }

    /// What an agent is called.
    fn agent_name(&self, agent: &str, cx: &gpui::App) -> String {
        let groups = self.state.read(cx).lineup().groups(agent, &[]);
        let group = groups.iter().find(|group| group.agent() == agent);
        group.map_or_else(|| agent.to_owned(), |group| group.label.clone())
    }

    /// The button that opens the session a routine works in.
    fn leads_to(
        &self,
        session: &Session,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tone = |fill| Tone {
            text: palette.high(),
            fill,
            edge: edge(palette),
        };
        let skin = Skin {
            tones: Tones {
                rest: tone(palette.srf()),
                hovered: tone(filled(palette)),
            },
            ..Skin::quiet(palette.high(), true, 7.0, palette)
        };
        let title = div()
            .flex()
            .flex_1()
            .min_w_0()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .child(label(session.title.clone()).cut());
        let arrow = div()
            .flex_none()
            .text_color(palette.dim())
            .child(icon(Icon::ArrowRight, 11.0));
        let id = session.id.clone();
        button("session", skin, true, window, cx)
            .aria_label(session.title.clone())
            .w_full()
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(9.0))
            .child(logo(session.tool.clone(), 12.0))
            .child(title)
            .child(arrow)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.update(cx, |state, cx| state.open_chat(&id, cx));
            }))
    }

    fn recent_runs(
        &self,
        runs: &[Arc<Run>],
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = scene.palette;
        let plural = if runs.len() == 1 { "" } else { "s" };
        let count = aside(format!("{} run{plural}", runs.len()), palette).into_any_element();
        let content = if runs.is_empty() {
            no_runs(palette)
        } else {
            let rows = runs.iter().take(LATEST);
            let rows = rows.map(|run| self.recent(run, room, scene, window, cx));
            let rows: Vec<_> = rows.collect();
            div().flex().flex_col().gap(px(6.0)).children(rows)
        };
        panel(AROUND, palette)
            .child(panel_head("Recent runs", Some(count), palette))
            .child(content)
    }
}

/// What a routine is, over `room` at least.
fn identity(routine: &Routine, room: f32, facts: &Facts, scene: &Scene, cx: &gpui::App) -> Div {
    let palette = scene.palette;
    let name = div()
        .flex()
        .min_w_0()
        .text_size(px(18.0))
        .line_height(relative(1.2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(routine.name.clone()).spacing(-0.01).cut());
    let about = div()
        .mt(px(4.0))
        .text_size(px(12.0))
        .line_height(relative(1.45))
        .text_color(palette.dim())
        .child(paragraph(routine.description.clone()).in_room_of(room));
    let folder = div()
        .flex()
        .min_w_0()
        .font_family(mono(cx))
        .text_size(px(10.5))
        .text_color(palette.ghost())
        .child(label(folder_name(&facts.folder).to_owned()).cut());
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(high(21.6, name, palette))
        .child(about)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .mt(px(10.0))
                .child(runs_on(facts, palette))
                .child(folder),
        )
        .child(chips(routine, facts, scene).mt(px(10.0)))
}

fn figures(routine: &Routine, runs: &[Arc<Run>], room: f32, scene: &Scene, cx: &gpui::App) -> Div {
    const SIZE: f32 = 13.0;
    let palette = scene.palette;
    let of_book = &scene.book;
    let success = of_book.success(&routine.id, LATEST);
    let average = of_book.average(&routine.id);
    let none = || ("—".to_owned(), palette.dim());
    let is_known = |text: String| (text, palette.high());
    let told = |(number, color): (String, _), more: String| {
        figure(number, SIZE, color, more, palette).into_any_element()
    };
    let total = is_known(runs.len().to_string());
    let since = format!("since {}", scene.past(routine.created_at));
    let share = success.map_or("—".to_owned(), |share| format!("{share}%"));
    let of = if success.is_none() {
        "awaiting first run"
    } else {
        "last 14"
    };
    let took = average.map_or_else(none, |took| is_known(labels::duration(took)));
    let of_none = if average.is_none() { "no data" } else { "" };
    let last = runs.first();
    let last_at = last.map_or_else(none, |run| is_known(scene.past(run.started_at)));
    let last_was = match last.map(|run| (run.status, run.needs_user)) {
        None => "never",
        Some((Status::Running, true)) => "needs you",
        Some((Status::Running, false)) => "running",
        Some((Status::Ok, _)) => "ok",
        Some((Status::Error, _)) => "error",
    };
    let next = next_run(routine, 12.5, scene, cx);
    let count = fitting(room, 130.0, GAP).min(6);
    let across = (room + GAP) / f32::from(count) - GAP;
    let cells = [
        (
            "Schedule",
            runs_when(routine, across, palette, cx).into_any_element(),
        ),
        ("Total runs", told(total, since)),
        (
            "Success",
            told((share, success_color(success, palette)), of.to_owned()),
        ),
        ("Avg duration", told(took, of_none.to_owned())),
        ("Last run", told(last_at, last_was.to_owned())),
        ("Next run", next.into_any_element()),
    ];
    div()
        .grid()
        .grid_cols(count)
        .gap(px(GAP))
        .children(cells.map(|(name, value)| stat(name, value, palette)))
}

/// What a routine's agent is told, in a panel of `width`.
fn instructions(routine: &Routine, width: f32, palette: Palette) -> Div {
    const NONE: &str = "No instructions provided. Edit this routine to add them.";
    let text = &routine.instructions;
    let letters = text.encode_utf16().count();
    let words = text.split_whitespace().count();
    let counts = div()
        .flex()
        .flex_none()
        .gap(px(12.0))
        .child(aside(format!("{letters} chars"), palette))
        .child(aside(format!("{words} words"), palette));
    panel(AROUND, palette)
        .child(panel_head(
            "Instructions",
            Some(counts.into_any_element()),
            palette,
        ))
        .child(told(text, NONE, width - 34.0, palette).min_h(px(120.0)))
}

/// Instructions over `room`, or that there are `none`.
pub fn told(text: &str, none: &'static str, room: f32, palette: Palette) -> Div {
    let shown = div().text_size(px(12.5)).line_height(relative(1.6));
    if text.is_empty() {
        let none = paragraph(none).in_room_of(room);
        shown.italic().text_color(palette.ghost()).child(none)
    } else {
        let text = written(text).in_room_of(room);
        shown.text_color(palette.high()).child(text)
    }
}

/// When a routine runs next, three times.
fn coming_runs(routine: &Routine, scene: &Scene, cx: &gpui::App) -> Option<Div> {
    let palette = scene.palette;
    let all = upcoming(routine, scene.now, local_offset);
    if all.is_empty() {
        return None;
    }
    let count = aside(format!("next {}", all.len()), palette).into_any_element();
    let rows = all.into_iter().map(|at| {
        let clock = div()
            .flex_none()
            .text_color(palette.ghost())
            .child(icon(Icon::ClockFour, 11.0));
        let when = div()
            .flex()
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label(labels::moment(at, local_offset)));
        let left = div()
            .flex()
            .font_family(mono(cx))
            .text_color(palette.ghost())
            .child(label(labels::until(at, scene.now, local_offset)));
        let line = div()
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(11.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(clock)
                    .child(when),
            )
            .child(left);
        high(17.25, line, palette)
    });
    let shown = panel(AROUND, palette)
        .mb(px(GAP))
        .child(panel_head("Upcoming runs", Some(count), palette))
        .child(div().flex().flex_col().gap(px(6.0)).children(rows));
    Some(shown)
}

/// What shows before the first run.
fn no_runs(palette: Palette) -> Div {
    const ABOUT: &str = "Each execution will appear here with its status, duration, and a link \
                         into the session that ran it.";
    let line = |text: SharedString, size, color| {
        div()
            .text_size(px(size))
            .text_center()
            .text_color(color)
            .child(paragraph(text))
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .py(px(26.0))
        .px(px(16.0))
        .child(round_mark(12.0, 30.0, palette).mb(px(9.0)))
        .child(line("No runs yet".into(), 12.0, palette.low()).mb(px(2.0)))
        .child(line(ABOUT.into(), 10.5, palette.ghost()).max_w(px(360.0)))
}
