//! What goes on beside a chat (`workspace/panes/tasks-pane.tsx`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_host::session_tasks::{Output, SessionTasks, READS};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::tasks::{
    nothing, plain, Task as Item, TaskKind, TaskState, Tasks, SHOWN,
};
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, FontWeight, Hsla,
    MouseButton, SharedString, Stateful, Task, Window,
};
use gpui_base::motion::transition;
use tokio::sync::watch;

use super::selecting::Selecting;
use super::{empty, head_button};
use crate::assets::{mono, Icon};
use crate::chat::ink::{Ink, Kept};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::collapse::collapse;
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::{Look, Wrap};
use crate::ui::scroll::{thumb, SmoothScroll};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// What stays free beside the cards, and in one before and after what it opens
/// to.
const BESIDE: f32 = 12.0;
const BEFORE: f32 = 29.0;
const AFTER: f32 = 14.0;
/// How high what a task said is at most.
const HIGHEST: f32 = 300.0;
const TURNS: Duration = Duration::from_millis(160);
const TICKS: Duration = Duration::from_secs(1);

pub struct TasksView {
    state: Entity<AppState>,
    session: String,
    tasks: SessionTasks,
    now: Arc<Tasks>,
    /// The cards that were opened, by their tasks.
    cards: HashMap<String, Card>,
    shows_finished: bool,
    /// How many of those show at most.
    most: usize,
    selecting: Selecting,
    kept: Rc<Kept>,
    scroll: SmoothScroll,
    width: f32,
    _follows: [Task<()>; 2],
}

struct Card {
    is_open: bool,
    /// What the command wrote, once that is known: nothing if its file is gone.
    output: Option<Option<Output>>,
    scroll: SmoothScroll,
    _reads: Option<Task<()>>,
}

impl TasksView {
    pub fn new(state: Entity<AppState>, session: &str, cx: &mut Context<Self>) -> Self {
        let tasks = state.read(cx).tasks.clone();
        let mut changes = if session == draft::ID {
            // Nothing works in it yet.
            watch::Sender::default().subscribe()
        } else {
            tasks.watch(session)
        };
        let now = changes.borrow_and_update().clone();
        let follows = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let now = changes.borrow_and_update().clone();
                let told = this.update(cx, |this: &mut Self, cx| {
                    this.now = now;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        // The times of what runs go on.
        let ticks = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICKS).await;
            let told = this.update(cx, |this, cx| {
                if !this.now.running.is_empty() {
                    cx.notify();
                }
            });
            if told.is_err() {
                return;
            }
        });
        Self {
            state,
            session: session.to_owned(),
            tasks,
            now,
            cards: HashMap::new(),
            shows_finished: true,
            most: SHOWN,
            selecting: Selecting::new(cx),
            kept: Rc::default(),
            scroll: SmoothScroll::default(),
            width: 0.0,
            _follows: [follows, ticks],
        }
    }

    /// What is beside the panel's buttons while there is something to clear.
    pub fn options(&self, palette: Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.now.finished.is_empty() {
            return None;
        }
        let clear = head_button("Clear finished", Icon::Trash2, 15.0, false, palette);
        Some(clear.on_click(cx.listener(|this, _, _, _| {
            this.tasks.clear_finished(&this.session);
        })))
    }

    fn turn(&mut self, key: &str, cx: &mut Context<Self>) {
        // Only that of a command grows, and is followed.
        let is_command = self
            .find(key)
            .is_some_and(|item| item.kind == TaskKind::Command);
        let was_open = self.cards.get(key).is_some_and(|card| card.is_open);
        // One that is closed isn't read.
        let reads = (!was_open).then(|| self.read(key.to_owned(), cx));
        let card = self.cards.entry(key.to_owned()).or_insert_with(|| Card {
            is_open: false,
            output: None,
            scroll: SmoothScroll::default(),
            _reads: None,
        });
        card.is_open = !was_open;
        card._reads = reads;
        if card.is_open && is_command {
            card.scroll.keep_end();
        }
        cx.notify();
    }

    fn find(&self, key: &str) -> Option<&Item> {
        let mut all = self.now.running.iter().chain(&self.now.finished);
        all.find(|item| item.key == key)
    }

    /// Reads what a command writes, until it is done.
    fn read(&self, key: String, cx: &mut Context<Self>) -> Task<()> {
        let (tasks, runtime) = (self.tasks.clone(), self.state.read(cx).runtime.clone());
        cx.spawn(async move |this, cx| loop {
            let item = this.update(cx, |this, _| {
                let item = this.find(&key)?;
                Some((item.output_file.clone(), item.state == TaskState::Running))
            });
            let Ok(Some((file, is_running))) = item else {
                return;
            };
            if let Some(file) = file {
                let tasks = tasks.clone();
                let output = runtime
                    .spawn(async move { tasks.output(&file).await })
                    .await;
                let output = output.unwrap_or_default();
                let told = this.update(cx, |this, cx| {
                    if let Some(card) = this.cards.get_mut(&key) {
                        if card.output.as_ref() != Some(&output) {
                            card.output = Some(output);
                            cx.notify();
                        }
                    }
                });
                if told.is_err() {
                    return;
                }
            }
            if !is_running {
                return;
            }
            cx.background_executor().timer(READS).await;
        })
    }

    fn card(
        &self,
        nth: usize,
        item: &Item,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ink.palette;
        let key = SharedString::from(item.key.clone());
        let is_open = self.cards.get(&item.key).is_some_and(|card| card.is_open);
        window.with_id(key.clone(), |window| {
            let part = if is_open { 1.0 } else { 0.0 };
            let turned = transition("turned", part, over(TURNS, easing::EASE), window, cx);
            let head = self.head(&key, item, is_open, turned, palette, window, cx);
            // It is made once it was opened.
            let body = self.cards.get(&item.key).map(|card| {
                let ink = ink.of_item(nth, None);
                let body = div()
                    .pl(px(BEFORE))
                    .pr(px(AFTER))
                    .pb(px(12.0))
                    .child(self.body(item, card, &ink, window, cx));
                collapse("body", is_open, body, window, cx)
            });
            div()
                .id(key.clone())
                .group(key)
                .flex_none()
                .w_full()
                .rounded(px(11.0))
                .bg(palette.fg(if is_open { 0.055 } else { 0.04 }))
                .when(!is_open, |card| {
                    card.hover(|card| card.bg(palette.fg(0.06)))
                })
                .child(head)
                .children(body)
                .into_any_element()
        })
    }

    #[expect(clippy::too_many_arguments, reason = "all of it is the head's look")]
    fn head(
        &self,
        key: &SharedString,
        item: &Item,
        is_open: bool,
        turned: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let arrow = icon(Icon::ChevronRight, 13.0).turned(90.0 * turned);
        let arrow = div().flex_none().child(arrow);
        let arrow = if is_open {
            arrow.text_color(palette.dim())
        } else {
            arrow
                .opacity(0.55)
                .text_color(palette.ghost())
                .group_hover(key.clone(), |arrow| {
                    arrow.opacity(1.0).text_color(palette.dim())
                })
        };
        let word = item.word().map(|word| {
            let has_failed = item.state == TaskState::Failed;
            div()
                .flex_none()
                .when(has_failed, |state| state.text_color(red(palette)))
                .child(label(word))
        });
        let dot = word
            .is_some()
            .then(|| div().text_color(palette.ghost()).child(label("·")));
        let about = match &item.does {
            Some(does) => div()
                .min_w_0()
                .font_family(mono(cx))
                .text_size(px(11.5))
                .child(label(does.clone()).cut()),
            None => div().min_w_0().child(label(item.about.clone()).cut()),
        };
        let title = div()
            .id("title")
            .text_size(px(13.5))
            .line_height(px(18.0))
            .text_color(palette.fg(0.92))
            .child(label(item.title.clone()).spacing(-0.008).cut());
        let texts = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.0))
            .child(titled(title, item.title.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(5.0))
                    .text_size(px(12.5))
                    .line_height(px(16.0))
                    .text_color(palette.dim())
                    .children(word)
                    .children(dot)
                    .child(about),
            );
        let time = item.time(since_epoch()).map(|time| {
            div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(time).spacing(-0.005).tabular())
        });
        let stop = item.can_stop().then(|| {
            let stop = pressable("stop", "Stop")
                .flex_none()
                .justify_center()
                .size(px(24.0))
                .mr(px(-4.0))
                .ml(px(2.0))
                .rounded(px(7.0))
                .hover(|stop| stop.bg(palette.fg(0.09)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(div().size(px(10.0)).rounded(px(2.5)).bg(palette.fg(0.88)))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.tasks.stop(&this.session);
                }));
            titled(stop, "Stop — ends the agent's turn")
        });
        let key = item.key.clone();
        let head = pressable("head", item.title.clone())
            .aria_expanded(is_open)
            .w_full()
            .gap(px(8.0))
            .min_h(px(52.0))
            .py(px(9.0))
            .pl(px(8.0))
            .pr(px(12.0))
            .rounded(px(11.0))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(arrow)
            .child(texts)
            .children(time)
            .children(stop)
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&key, cx)));
        ringed(head, "head ring", 11.0, window, cx)
    }

    fn body(
        &self,
        item: &Item,
        card: &Card,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = ink.palette;
        let detail = div().flex().flex_col().w_full().gap(px(8.0));
        let quiet = |says: &'static str| {
            div()
                .py(px(2.0))
                .text_size(px(12.5))
                .line_height(relative(1.5))
                .text_color(palette.dim())
                .child(label(says))
        };
        let is_running = item.state == TaskState::Running;
        match item.kind {
            TaskKind::Command => {
                let color = |color| Look {
                    color: Some(color),
                    ..Look::default()
                };
                let command = item.command.as_ref().map(|command| {
                    let parts = vec![
                        ("$ ".into(), color(palette.ghost())),
                        (command.trim().to_owned().into(), color(palette.fg(0.82))),
                    ];
                    code(ink).child(
                        ink.text(parts, false)
                            .wrap(Wrap::Letters)
                            .within(px(ink.width)),
                    )
                });
                let read = card.output.as_ref().and_then(Option::as_ref);
                let text = match read {
                    Some(read) => read.text.clone(),
                    None => item.said.as_deref().map(plain).unwrap_or_default(),
                };
                let says = if text.is_empty() {
                    let is_read = item.output_file.is_none() || card.output.is_some();
                    quiet(nothing(is_read, is_running)).into_any_element()
                } else {
                    let mut parts = Vec::new();
                    if read.is_some_and(|read| read.is_cut) {
                        parts.push(("…\n".into(), color(palette.dim())));
                    }
                    parts.push((text.into(), color(palette.fg(0.74))));
                    let text = ink.text(parts, false).within(px(ink.width));
                    scrolled(card, code(ink).child(text), palette, window, cx)
                };
                detail
                    .children(command)
                    .child(div().h(px(1.0)).w_full().bg(palette.fg(0.07)))
                    .child(says)
            }
            TaskKind::Agent => {
                let says = match &item.said {
                    Some(said) => {
                        let said = ink.plain(said.clone(), palette.med());
                        let said = div()
                            .text_size(px(12.5))
                            .line_height(relative(1.55))
                            .child(said.within(px(ink.width)));
                        scrolled(card, said, palette, window, cx)
                    }
                    None if is_running => quiet("Working…").into_any_element(),
                    None => quiet("No result").into_any_element(),
                };
                let agent = item.agent.clone();
                let open = agent.map(|agent| {
                    link("View transcript", palette).on_click(cx.listener(move |this, _, _, cx| {
                        let session = this.session.clone();
                        this.state.update(cx, |state, cx| {
                            state.open_run(&session, &agent, cx);
                        });
                    }))
                });
                detail.child(says).children(open)
            }
            TaskKind::Server => {
                let address = item.address.clone().unwrap_or_default();
                let line = div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(7.0))
                    .text_size(px(12.5))
                    .line_height(relative(1.5));
                let shown = line
                    .text_color(palette.med())
                    .child(icon(Icon::Globe, 12.0))
                    .child(
                        div()
                            .min_w_0()
                            .font_family(ink.mono.clone())
                            .text_size(px(12.0))
                            .child(label(address.clone()).cut()),
                    );
                let folder = item.folder.as_ref().map(|folder| {
                    div()
                        .text_size(px(12.5))
                        .line_height(relative(1.5))
                        .text_color(palette.dim())
                        .child(paragraph(fleetify_viewmodel::steps::shorten_paths(folder)))
                });
                let open = link("Open in Browser", palette)
                    .on_click(move |_, _, cx| cx.open_url(&address));
                detail.child(shown).children(folder).child(open)
            }
        }
    }

    fn list(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let inside = self.width - 2.0 * BESIDE - BEFORE - AFTER;
        let ink = Ink::new(
            palette,
            mono(cx),
            self.selecting.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            self.session.as_str().into(),
            inside,
        );
        let now = self.now.clone();
        let caption = |says: &'static str, count: usize| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.5))
                .line_height(relative(1.5))
                .font_weight(FontWeight::MEDIUM)
                .child(label(says).spacing(-0.003))
                .child(
                    div()
                        .text_color(palette.ghost())
                        .child(label(count.to_string()).tabular()),
                )
        };
        let list = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .pt(px(4.0))
            .px(px(BESIDE))
            .pb(px(16.0));
        let mut parts: Vec<AnyElement> = Vec::new();
        if !now.running.is_empty() {
            let running = caption("Running", now.running.len())
                .pt(px(12.0))
                .px(px(4.0))
                .pb(px(4.0))
                .text_color(palette.dim());
            parts.push(running.into_any_element());
        }
        for (nth, item) in now.running.iter().enumerate() {
            parts.push(self.card(nth, item, &ink, window, cx));
        }
        if now.finished.is_empty() {
            return list.children(parts);
        }
        let is_open = self.shows_finished;
        let part = if is_open { 1.0 } else { 0.0 };
        let turned = transition("finished", part, over(TURNS, easing::EASE), window, cx);
        let finished = pressable("finished", "Finished")
            .aria_expanded(is_open)
            .gap(px(6.0))
            .pt(px(12.0))
            .px(px(4.0))
            .pb(px(4.0))
            .ml(px(-2.0))
            .text_color(palette.dim())
            .hover(|caption| caption.text_color(palette.med()))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(icon(Icon::ChevronRight, 13.0).turned(90.0 * turned))
            .child(caption("Finished", now.finished.len()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.shows_finished = !this.shows_finished;
                cx.notify();
            }));
        parts.push(finished.into_any_element());
        if is_open {
            for (nth, item) in now.finished.iter().take(self.most).enumerate() {
                let nth = now.running.len() + nth;
                parts.push(self.card(nth, item, &ink, window, cx));
            }
            let more = now.finished.len().saturating_sub(self.most).min(SHOWN);
            if more > 0 {
                let more = pressable("more", "Show more")
                    .self_center()
                    .flex_none()
                    .h(px(26.0))
                    .mt(px(4.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.dim())
                    .hover(|more| more.bg(palette.fg(0.06)).text_color(palette.high()))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(label(format!("Show {more} more")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.most += SHOWN;
                        cx.notify();
                    }));
                parts.push(more.into_any_element());
            }
        }
        list.children(parts)
    }
}

/// The colour of what failed.
fn red(palette: Palette) -> Hsla {
    gpui::rgb(palette.pick(0xe5735f, 0xc4432b)).into()
}

fn code(ink: &Ink) -> Div {
    div()
        .w_full()
        .font_family(ink.mono.clone())
        .text_size(px(12.0))
        .line_height(relative(1.6))
}

/// What a task said, which scrolls once it is too high.
fn scrolled(
    card: &Card,
    said: Div,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let scroll = &card.scroll;
    let (page, more, above) = scroll.place();
    div()
        .relative()
        .group("said")
        .child(
            scroll
                .area("said", window, cx)
                .max_h(px(HIGHEST))
                .child(said),
        )
        .children(thumb("said", page, more, above, palette))
        .child(scroll.keeper())
        .into_any_element()
}

fn link(name: &'static str, palette: Palette) -> Stateful<Div> {
    pressable(name, name)
        .self_start()
        .flex_none()
        .gap(px(4.0))
        .h(px(24.0))
        .ml(px(-1.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .bg(palette.fg(0.07))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.med())
        .hover(|link| link.bg(palette.fg(0.12)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(label(name))
        .child(icon(Icon::ArrowUpRight, 12.0))
}

fn since_epoch() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

impl Render for TasksView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selecting.texts.begin();
        let palette = palette(window, cx);
        let measured = measured(cx.weak_entity(), |this: &mut Self| &mut this.width);
        let whole = div().relative().size_full().child(measured);
        if self.now.running.is_empty() && self.now.finished.is_empty() {
            return whole.child(empty(
                Icon::ListChecks,
                "No background tasks",
                "Sub-agents, commands the agent leaves running and your dev servers show up here \
                 while they work.",
                palette,
            ));
        }
        if self.width <= 0.0 {
            return whole;
        }
        let area = self
            .scroll
            .area("tasks", window, cx)
            .child(self.list(palette, window, cx));
        let area = self.scroll.with_thumb("tasks", area, palette).size_full();
        let area = self
            .selecting
            .in_area(area, |this: &mut Self| &mut this.selecting, cx);
        whole.child(area)
    }
}

/// Tells a view how wide it is, and has it drawn again when that changes: its
/// lines are broken by it.
pub fn measured<V: 'static>(
    view: gpui::WeakEntity<V>,
    width: fn(&mut V) -> &mut f32,
) -> impl IntoElement {
    let measure = move |bounds: gpui::Bounds<gpui::Pixels>, _: &mut Window, cx: &mut App| {
        let now = f32::from(bounds.size.width);
        let _ = view.update(cx, |view, cx| {
            if *width(view) != now {
                *width(view) = now;
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }
        });
    };
    canvas(measure, |_, (), _, _| ()).absolute().inset_0()
}
