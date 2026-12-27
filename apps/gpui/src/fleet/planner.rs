//! A goal for Fleet over the composer: the plan of who does what, for the user
//! to agree to, and then how far the agents are (`chat/chat-view.tsx`,
//! `plan-preview-card.tsx` and `batch-progress-card.tsx`).

use std::mem::{discriminant, Discriminant};
use std::time::Duration;

use fleetify_client::protocol::{BatchDispatch, Dispatch, FleetBatch};
use fleetify_client::Client;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::plan::{new_agent, Phase, Preview, PICK_A_FOLDER, PLANNING};
use fleetify_viewmodel::sessions::SessionListVm;
use gpui::{
    div, prelude::*, px, relative, rgba, Animation, AnimationExt as _, AnyElement, ClickEvent,
    Context, Div, Entity, FontWeight, Hsla, PathPromptOptions, SharedString, Stateful, Task,
    Window,
};
use tokio::runtime::Handle;

use crate::assets::Icon;
use crate::overlays::Overlays;
use crate::settings::parts::{filled, line, strong_line};
use crate::state::AppState;
use crate::theme::{curve, palette, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::rich::{rich, Look};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph, written};
use fleetify_host::new_session::said;

const NOT_GIVEN: &str = "Couldn't give out the tasks";
/// How often the agents are asked how far they are.
const ASKS: Duration = Duration::from_secs(2);
const COMES: Duration = Duration::from_millis(180);
/// The box's sides, and a row's.
const BESIDE: f32 = 2.0 * 13.0;
const ROW_BESIDE: f32 = 2.0 * 9.0;
/// What a row has beside its text.
const REMOVE: f32 = 16.0;
const DOT: f32 = 7.0;
const GAP: f32 = 7.0;
/// What of the page stays free over the box, and what it has besides its rows.
const OVER: f32 = 170.0;
const LEAST: f32 = 120.0;

/// What the user wants to have done.
#[derive(Clone, Default)]
struct Goal {
    /// Counts them, so that each has a box of its own.
    nth: usize,
    text: String,
}

/// What Fleet does for the user's goals. It goes on while another page shows.
/// The box is the last goal's; those before it are still given out.
pub struct Planner {
    runtime: Handle,
    client: Client,
    sessions: SessionListVm,
    overlays: Entity<Overlays>,
    phase: Phase,
    goal: Goal,
    /// Whether the user picks a folder in the system's window.
    is_picking: bool,
}

impl Planner {
    pub fn new(
        runtime: Handle,
        client: Client,
        sessions: SessionListVm,
        overlays: Entity<Overlays>,
    ) -> Self {
        Self {
            runtime,
            client,
            sessions,
            overlays,
            phase: Phase::Idle,
            goal: Goal::default(),
            is_picking: false,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }

    fn turn_to(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        cx.notify();
    }

    fn is_shown(&self, goal: &Goal) -> bool {
        self.goal.nth == goal.nth
    }

    /// Shows where `goal` is, unless the box is another one's by now.
    fn show(&mut self, goal: &Goal, phase: Phase, cx: &mut Context<Self>) {
        if self.is_shown(goal) {
            self.turn_to(phase, cx);
        }
    }

    /// Has Fleet plan `goal`. If it `gives_out` the tasks, the user isn't asked
    /// first.
    pub fn plan(
        &mut self,
        goal: &str,
        gives_out: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal = Goal {
            nth: self.goal.nth + 1,
            text: goal.to_owned(),
        };
        self.turn_to(Phase::Planning, cx);
        let (client, goal) = (self.client.clone(), self.goal.clone());
        let text = goal.text.clone();
        let planned = self
            .runtime
            .spawn(async move { client.plan_fleet(&text).await });
        cx.spawn_in(window, async move |this, cx| {
            let preview = match planned.await {
                Ok(Ok(plan)) => Preview::from(plan),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "couldn't plan a goal");
                    Preview::unreached()
                }
                Err(error) => {
                    tracing::error!(%error, "a plan ended");
                    Preview::unreached()
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if gives_out && !preview.needs_agent {
                    // Nobody saw it, so nobody agreed to it.
                    this.give_out(goal, preview, false, window, cx);
                } else if gives_out && !this.is_shown(&goal) {
                    let why = preview.says().unwrap_or_default();
                    this.tell(NOT_GIVEN, format!("“{}”: {why}", goal.text), window, cx);
                } else {
                    this.show(&goal, Phase::Preview(preview), cx);
                }
            });
        })
        .detach();
    }

    /// Gives the tasks out.
    fn give_out(
        &mut self,
        goal: Goal,
        preview: Preview,
        is_approved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show(&goal, Phase::Planning, cx);
        let (client, text) = (self.client.clone(), goal.text.clone());
        let dispatches = preview.dispatches.clone();
        let given = self
            .runtime
            .spawn(async move { client.delegate_fleet(&dispatches, &text, is_approved).await });
        cx.spawn_in(window, async move |this, cx| {
            let given = match given.await {
                Ok(given) => given.map_err(said),
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update_in(cx, |this, window, cx| match given {
                Ok(batch) => this.show(&goal, Phase::Tracking(batch), cx),
                Err(why) => {
                    this.show(&goal, Phase::Preview(preview), cx);
                    this.tell(NOT_GIVEN, why, window, cx);
                }
            });
        })
        .detach();
    }

    /// Asks for a folder, and has a new agent reach the goal there.
    fn run_in_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_picking {
            return;
        }
        self.is_picking = true;
        let goal = self.goal.clone();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let folder = match picked.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Ok(None),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_picking = false;
                match folder {
                    // The user went on to another goal, or dropped this one.
                    _ if !this.is_shown(&goal) => {}
                    Ok(Some(folder)) => {
                        this.run_in(goal, &folder.display().to_string(), window, cx);
                    }
                    Ok(None) => {}
                    Err(why) => this.tell("Couldn't pick a folder", why, window, cx),
                }
            });
        })
        .detach();
    }

    /// Makes an agent in `folder` for `goal`. The user picked it for that, so
    /// they agreed. If the goal can't be given out, the agent is there for
    /// another try.
    fn run_in(&mut self, goal: Goal, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.phase, Phase::Planning);
        cx.notify();
        let (client, new) = (self.client.clone(), new_agent(folder));
        let made = self
            .runtime
            .spawn(async move { client.create_session(&new).await });
        cx.spawn_in(window, async move |this, cx| {
            let made = match made.await {
                Ok(made) => made.map_err(said),
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(agent) => {
                    let preview = Preview::for_agent(&agent, &goal.text);
                    this.sessions.add(agent);
                    this.give_out(goal, preview, true, window, cx);
                }
                Err(why) => {
                    this.show(&goal, before, cx);
                    this.tell("Couldn't start an agent there", why, window, cx);
                }
            });
        })
        .detach();
    }

    fn tell(&self, title: &'static str, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays
            .update(cx, |overlays, cx| overlays.tell(title, why, window, cx));
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Phase::Preview(preview) = &self.phase {
            let (goal, preview) = (self.goal.clone(), preview.clone());
            self.give_out(goal, preview, true, window, cx);
        }
    }

    fn leave_out(&mut self, nth: usize, cx: &mut Context<Self>) {
        if let Phase::Preview(preview) = &mut self.phase {
            preview.leave_out(nth);
            cx.notify();
        }
    }

    /// The user is done with the goal, or drops it.
    fn close(&mut self, cx: &mut Context<Self>) {
        // What still comes for it has no box any more.
        self.goal.nth += 1;
        self.turn_to(Phase::Idle, cx);
    }

    /// The batch whose agents are still at it.
    fn unfinished(&self) -> Option<&str> {
        match &self.phase {
            Phase::Tracking(batch) if !batch.done => Some(&batch.batch_id),
            _ => None,
        }
    }

    fn take(&mut self, asked: &str, batch: FleetBatch, cx: &mut Context<Self>) {
        if self.unfinished() == Some(asked) {
            self.turn_to(Phase::Tracking(batch), cx);
        }
    }
}

/// The box with the goal. It asks how far the agents are while it is there.
pub struct PlanBox {
    state: Entity<AppState>,
    planner: Entity<Planner>,
    is_window_seen: bool,
    /// The batch that is asked about.
    asks: Option<(String, Task<()>)>,
    scroll: SmoothScroll,
    /// The goal and the phase that the scroll place belongs to.
    shows: (usize, Discriminant<Phase>),
    /// How wide it is, and how high its rows can be.
    width: f32,
    most: f32,
}

impl PlanBox {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let planner = state.read(cx).planner.clone();
        cx.observe(&planner, |this, _, cx| this.ask_or_rest(cx))
            .detach();
        let seen = cx.weak_entity();
        window
            .observe_window_visibility(move |visibility, _, cx| {
                let is_seen = visibility.is_visible();
                let _ = seen.update(cx, |this, cx| {
                    this.is_window_seen = is_seen;
                    this.ask_or_rest(cx);
                });
            })
            .detach();
        let mut this = Self {
            state,
            planner,
            is_window_seen: true,
            asks: None,
            scroll: SmoothScroll::default(),
            shows: (0, discriminant(&Phase::Idle)),
            width: 0.0,
            most: LEAST,
        };
        this.ask_or_rest(cx);
        this
    }

    /// Takes how wide it is, and where it ends in the window.
    pub fn set_room(&mut self, width: f32, end: f32) {
        self.width = width;
        self.most = (end - OVER).max(LEAST);
    }

    fn ask_or_rest(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let planner = self.planner.read(cx);
        let shows = (planner.goal.nth, discriminant(&planner.phase));
        if self.shows != shows {
            self.shows = shows;
            // Another list is read from its start.
            self.scroll.reset();
        }
        let batch = planner.unfinished();
        let batch = batch.filter(|_| self.is_window_seen).map(str::to_owned);
        if self.asks.as_ref().map(|(asked, _)| asked) == batch.as_ref() {
            return;
        }
        self.asks = batch.map(|batch| (batch.clone(), self.ask(batch, cx)));
    }

    fn ask(&self, batch: String, cx: &mut Context<Self>) -> Task<()> {
        let (client, runtime) = {
            let planner = self.planner.read(cx);
            (planner.client.clone(), planner.runtime.clone())
        };
        let planner = self.planner.downgrade();
        cx.spawn(async move |_, cx| loop {
            let (asks, id) = (client.clone(), batch.clone());
            let now = runtime.spawn(async move { asks.fleet_batch(&id).await });
            match now.await {
                Ok(Ok(now)) => {
                    if planner
                        .update(cx, |planner, cx| planner.take(&batch, now, cx))
                        .is_err()
                    {
                        return;
                    }
                }
                // It is asked again anyway.
                Ok(Err(error)) => tracing::debug!(%error, "couldn't see how far a batch is"),
                Err(error) => tracing::error!(%error, "a look at a batch ended"),
            }
            cx.background_executor().timer(ASKS).await;
        })
    }

    fn planning(palette: Palette) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.5))
            .line_height(relative(1.5))
            .text_color(palette.med())
            .child(loader(13.0, blue()))
            .child(label(PLANNING))
    }

    fn preview(
        &self,
        preview: &Preview,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let says = preview.says().map(|says| {
            div()
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(palette.med())
                .child(paragraph(says.to_owned()).within(px(self.width - BESIDE)))
        });
        let rows: Vec<_> = preview
            .dispatches
            .iter()
            .enumerate()
            .map(|(nth, one)| self.dispatch(nth, one, palette, window, cx))
            .collect();
        let count = rows.len();
        let agree = (count > 0).then(|| {
            let name = SharedString::from(format!("Dispatch all ({count})"));
            let sign = icon(Icon::ArrowRight, 11.0).into_any_element();
            small(filled_button("dispatch", name, sign, palette, window, cx)).on_click(cx.listener(
                |this, _, window, cx| {
                    this.planner
                        .update(cx, |planner, cx| planner.agree(window, cx));
                },
            ))
        });
        let cancel = small(self.cancel(palette, window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .mt(px(9.0))
            .children(says)
            .children((count > 0).then(|| self.rows(rows, 8.0, palette, window, cx)))
            .child(div().flex().gap(px(6.0)).children(agree).child(cancel))
    }

    fn rows(
        &self,
        rows: Vec<Div>,
        gap: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let list = div().flex().flex_col().gap(px(gap)).children(rows);
        let area = self.scroll.area("rows", window, cx);
        let area = area.max_h(px(self.most)).child(list);
        self.scroll.with_thumb("plan", area, palette)
    }

    fn dispatch(
        &self,
        nth: usize,
        one: &Dispatch,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = self.state.read(cx);
        let title = state.session(&one.target_id);
        let title = title.map_or(&*one.target_id, |session| &*session.title);
        let title = SharedString::from(title.to_owned());
        let room = px(self.width - BESIDE - ROW_BESIDE - GAP - REMOVE);
        let remove = ringed(
            pressable(("remove", nth), "Remove dispatch"),
            SharedString::from(format!("remove-{nth}")),
            4.0,
            window,
            cx,
        )
        .flex_none()
        .p(px(2.0))
        .text_color(palette.ghost())
        .child(icon(Icon::X, 12.0))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            // The second press of a double click would be on the next task.
            if event.click_count() > 1 {
                return;
            }
            this.planner
                .update(cx, |planner, cx| planner.leave_out(nth, cx));
        }));
        row(palette)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        name_line()
                            .text_color(palette.high())
                            .child(paragraph(title).within(room)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(palette.low())
                            .child(written(&one.task).within(room)),
                    ),
            )
            .child(remove)
    }

    fn needs_agent(
        &self,
        preview: &Preview,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let room = px(self.width - BESIDE);
        let says = |text: &str, size: f32, color: Hsla| {
            div()
                .text_size(px(size))
                .line_height(relative(1.5))
                .text_color(color)
                .child(paragraph(text.to_owned()).within(room))
        };
        let name = "Pick a folder & run here".into();
        let sign = icon(Icon::FolderOpen, 13.0).into_any_element();
        let pick = medium(filled_button("pick", name, sign, palette, window, cx)).on_click(
            cx.listener(|this, _, window, cx| {
                this.planner
                    .update(cx, |planner, cx| planner.run_in_folder(window, cx));
            }),
        );
        let cancel = medium(self.cancel(palette, window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .children(preview.says().map(|text| says(text, 12.5, palette.med())))
            .child(says(PICK_A_FOLDER, 11.5, palette.low()))
            .child(div().flex().gap(px(8.0)).child(pick).child(cancel))
    }

    fn cancel(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        outlined("cancel", "Cancel", palette, window, cx).on_click(cx.listener(|this, _, _, cx| {
            this.planner.update(cx, |planner, cx| planner.close(cx));
        }))
    }

    fn tracking(
        &self,
        batch: &FleetBatch,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = batch.dispatches.iter();
        let rows = rows.map(|one| self.progress(one, palette)).collect();
        let done = outlined("done", "Done", palette, window, cx)
            .self_start()
            .mt(px(10.0))
            .py(px(5.0))
            .px(px(11.0))
            .rounded(px(7.0))
            .text_size(px(12.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, _, cx| {
                this.planner.update(cx, |planner, cx| planner.close(cx));
            }));
        div()
            .flex()
            .flex_col()
            .child(self.rows(rows, 6.0, palette, window, cx).mt(px(9.0)))
            .child(done)
    }

    fn progress(&self, one: &BatchDispatch, palette: Palette) -> Div {
        let color = match &*one.status {
            "running" => blue(),
            "done" => rgba(0x4a_de_80_f2).into(),
            "failed" => rgba(0xf8_71_71_f2).into(),
            _ => palette.ghost(),
        };
        let room = px(self.width - BESIDE - ROW_BESIDE - GAP - DOT);
        let title = rich(vec![
            (format!("{} ", one.target_title).into(), Look::default()),
            (
                format!("· {}", one.status).into(),
                Look {
                    color: Some(color),
                    weight: Some(FontWeight::MEDIUM),
                    ..Look::default()
                },
            ),
        ]);
        let is_wrong = !one.error.is_empty();
        let more = if is_wrong { &one.error } else { &one.summary };
        let more = (!more.is_empty()).then(|| {
            let color = if is_wrong {
                rgba(0xf8_71_71_e6).into()
            } else {
                palette.low()
            };
            div()
                .text_size(px(11.0))
                .line_height(relative(1.4))
                .text_color(color)
                .child(written(more).within(room))
        });
        let dot = div()
            .flex_none()
            .size(px(DOT))
            .mt(px(5.0))
            .rounded_full()
            .bg(color);
        row(palette).child(dot).child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    name_line()
                        .text_color(palette.high())
                        .child(title.within(room)),
                )
                .children(more),
        )
    }
}

impl Render for PlanBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (phase, nth) = {
            let planner = self.planner.read(cx);
            (planner.phase.clone(), planner.goal.nth)
        };
        let content = match &phase {
            Phase::Idle => return div().into_any_element(),
            Phase::Planning => Self::planning(palette),
            Phase::Preview(preview) if preview.needs_agent => {
                self.needs_agent(preview, palette, window, cx)
            }
            Phase::Preview(preview) => self.preview(preview, palette, window, cx),
            Phase::Tracking(batch) => self.tracking(batch, palette, window, cx),
        };
        let comes = Animation::new(COMES).with_easing(curve(easing::ARRIVE));
        div()
            .relative()
            .w_full()
            .mb(px(8.0))
            .py(px(10.0))
            .px(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .occlude()
            .child(content)
            .with_animation(("comes", nth), comes, |shown, time| {
                shown.left(px(40.0 * (1.0 - time))).opacity(time)
            })
            .into_any_element()
    }
}

/// `rgba(96,165,250,.95)`
pub fn blue() -> Hsla {
    rgba(0x60_a5_fa_f2).into()
}

fn name_line() -> Div {
    div()
        .text_size(px(11.0))
        .line_height(relative(1.5))
        .font_weight(FontWeight::SEMIBOLD)
}

fn row(palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_start()
        .gap(px(GAP))
        .py(px(6.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
}

fn small(button: Stateful<Div>) -> Stateful<Div> {
    button
        .gap(px(5.0))
        .py(px(5.0))
        .px(px(11.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .line_height(relative(1.5))
}

fn medium(button: Stateful<Div>) -> Stateful<Div> {
    button
        .gap(px(6.0))
        .py(px(6.0))
        .px(px(12.0))
        .rounded(px(7.0))
        .text_size(px(12.5))
        .line_height(relative(1.5))
}

fn filled_button(
    key: &'static str,
    name: SharedString,
    sign: AnyElement,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<PlanBox>,
) -> Stateful<Div> {
    ringed(pressable(key, name.clone()), key, 6.0, window, cx)
        .flex_none()
        .border_1()
        .border_color(strong_line(palette))
        .bg(filled(palette))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(sign)
        .child(label(name))
}

fn outlined(
    key: &'static str,
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<PlanBox>,
) -> Stateful<Div> {
    ringed(pressable(key, name), key, 6.0, window, cx)
        .flex_none()
        .border_1()
        .border_color(line(palette))
        .text_color(palette.med())
        .child(label(name))
}
