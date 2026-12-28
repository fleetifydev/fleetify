//! What became of one run (`RunDetailView`).

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_host::routines::Routines;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Message, Transcript};
use fleetify_viewmodel::observe::{Gap, Shown, Update};
use fleetify_viewmodel::routines::activity::{lacks_start, of_run, parts, summary, Call, Part};
use fleetify_viewmodel::routines::{labels, Routine, Run};
use fleetify_viewmodel::steps::{Line, Names};
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, Entity, Hsla, SharedString, Task,
    Window,
};
use gpui_base::motion::{transition, MotionReveal};

use super::detail::told;
use super::kit::{
    aside, facts_of, panel, panel_head, runs_on, standing, stop_mark, Pill, Scene, UNEASY,
};
use crate::assets::{mono, Icon};
use crate::chat::ink::{whole, Ink, Kept, Measure};
use crate::chat::markdown::markdown;
use crate::settings::parts::RED;
use crate::settings::providers::kit::redrawn_by;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::text::{label, paragraph};
use crate::workspace::selecting::Selecting;
use fleetify_tokens::motion::easing;

/// How far apart the panels are.
const GAP: f32 = 14.0;
const AROUND: [f32; 2] = [12.0, 16.0];

/// The chat of a run's session.
struct Followed {
    chat: ChatTranscriptVm,
    shown: Shown<Transcript>,
    /// The oldest message when older ones were asked for last.
    read_before: Option<String>,
    _follows: Task<()>,
}

pub struct RunView {
    state: Entity<AppState>,
    routines: Routines,
    run: String,
    /// How wide it is.
    pub room: f32,
    /// Once the run has a session.
    followed: Option<Followed>,
    /// The groups of tool calls that are open.
    open: HashSet<SharedString>,
    selecting: Selecting,
    kept: Rc<Kept>,
    _redrawn: Task<()>,
}

impl RunView {
    pub fn new(state: Entity<AppState>, run: String, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        // A run gets its session a moment after it began.
        cx.observe_self(|this, cx| this.follow(cx)).detach();
        cx.on_release(|this, cx| this.kept.drop_pictures(cx))
            .detach();
        let routines = state.read(cx).routines.clone();
        let mut this = Self {
            state,
            _redrawn: redrawn_by(routines.book(), cx),
            routines,
            run,
            room: 0.0,
            followed: None,
            open: HashSet::new(),
            selecting: Selecting::new(cx),
            kept: Rc::default(),
        };
        this.follow(cx);
        this
    }

    /// Opens the chat of the run's session, once there is one.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let book = self.routines.known();
        let session = book.run(&self.run).and_then(|run| run.session_id.as_ref());
        let is_followed = |id: &String| {
            let followed = self.followed.as_ref();
            followed.is_some_and(|followed| followed.chat.session_id() == id)
        };
        let Some(session) = session.filter(|id| !is_followed(id)) else {
            return;
        };
        let chat = self.state.update(cx, |state, cx| {
            state.need_servers(session, cx);
            state.chats().open(session)
        });
        let observed = chat.transcript().clone();
        let follows = cx.spawn(async move |this, cx| loop {
            let mut changes = observed.subscribe();
            loop {
                let Some(update) = changes.next().await else {
                    return;
                };
                let kept = this.update(cx, |this: &mut Self, cx| {
                    cx.notify();
                    this.keep(update)
                });
                match kept {
                    Ok(Ok(())) => {}
                    // An update was missed: a new subscription starts from the
                    // whole.
                    Ok(Err(_)) => break,
                    Err(_) => return,
                }
            }
        });
        self.followed = Some(Followed {
            chat,
            shown: Shown::default(),
            read_before: None,
            _follows: follows,
        });
    }

    /// Takes over what changed in the chat, and has it read further back until
    /// it is known where the run began.
    fn keep(&mut self, update: Update<Transcript>) -> Result<(), Gap> {
        let Some(followed) = &mut self.followed else {
            return Ok(());
        };
        followed.shown.update(update)?;
        let transcript = &followed.shown.snapshot;
        let book = self.routines.known();
        let lacks_start = book
            .run(&self.run)
            .is_some_and(|run| lacks_start(transcript, run));
        if lacks_start {
            let oldest = transcript.messages.first();
            let oldest = oldest.map(|message| message.id.clone());
            // Asked for once: if they couldn't be read, they are still missing.
            if followed.read_before != oldest {
                followed.read_before = oldest;
                followed.chat.load_older();
            }
        }
        Ok(())
    }

    /// How the run stands.
    fn hero(
        &self,
        run: &Arc<Run>,
        routine: &Routine,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = scene.palette;
        let red: Hsla = gpui::rgb(RED).into();
        let facts = facts_of(routine, &[], self.state.read(cx));
        let took = run.took();
        let took = took.map(|took| format!(" · {}", labels::duration(took)));
        let when = scene.past(run.started_at) + &took.unwrap_or_default();
        let when = div()
            .flex()
            .flex_none()
            .font_family(mono(cx))
            .text_size(px(11.0))
            .text_color(palette.dim())
            .child(label(when));
        let open = run.session_id.clone().map(|session| {
            Pill::Outlined
                .button("Open in chat", None, palette, window, cx)
                .child(div().ml(px(4.0)).child(icon(Icon::ArrowRight, 10.0)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state
                        .update(cx, |state, cx| state.open_chat(&session, cx));
                }))
        });
        let stop = run.is_running().then(|| {
            let mark = div().mr(px(5.0)).child(stop_mark(9.0)).into_any_element();
            let run = run.id.clone();
            Pill::Red
                .button("Stop", Some(mark), palette, window, cx)
                .on_click(cx.listener(move |this, _, _, _| this.routines.stop_run(&run)))
        });
        let error = run.error.clone().map(|why| {
            div()
                .mt(px(8.0))
                .py(px(6.0))
                .px(px(9.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(red.opacity(0.25))
                .bg(red.opacity(0.08))
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(gpui::rgb(UNEASY))
                .child(paragraph(why).in_room_of(self.room - 54.0))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .mb(px(6.0))
            .child(standing(run, palette))
            .child(runs_on(&facts, palette))
            .child(when)
            .child(div().flex_1())
            .children(open)
            .children(stop);
        panel([14.0, 16.0], palette).child(head).children(error)
    }

    /// What its agent did.
    fn activity(
        &self,
        run: &Run,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let transcript = self.followed.as_ref();
        let transcript = transcript.map(|followed| &followed.shown.snapshot);
        let messages = transcript.map(|transcript| transcript.messages.clone());
        let messages = messages.unwrap_or_default();
        let of_run = of_run(&messages, run);
        let plural = if of_run.len() == 1 { "" } else { "s" };
        let count = aside(format!("{} message{plural}", of_run.len()), palette);
        let history = transcript.map(|transcript| &transcript.history);
        let is_loading = history.is_some_and(|history| !history.loaded || history.loading_older);
        let trouble = history.and_then(|history| history.trouble.clone());
        let content = if !of_run.is_empty() {
            self.messages(&of_run, palette, window, cx)
        } else if let Some(why) = trouble {
            let why = paragraph(SharedString::from(why)).in_room_of(self.room - 50.0);
            div()
                .py(px(12.0))
                .px(px(8.0))
                .text_size(px(11.5))
                .text_color(gpui::rgb(UNEASY))
                .child(why)
        } else {
            let says = if is_loading {
                "Loading messages…"
            } else if run.is_running() {
                "Waiting for the first message…"
            } else {
                "No messages recorded for this run."
            };
            let says = div()
                .flex()
                .justify_center()
                .text_size(px(11.5))
                .text_color(palette.dim())
                .child(label(says));
            high(17.25, says, palette).my(px(18.0))
        };
        panel(AROUND, palette)
            .child(panel_head(
                "Activity",
                Some(count.into_any_element()),
                palette,
            ))
            .child(content)
    }

    fn messages(
        &self,
        of_run: &[&Arc<Message>],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let session = self.followed.as_ref();
        let session = session.map_or("", |followed| followed.chat.session_id());
        let ink = Ink::new(
            palette,
            mono(cx),
            self.selecting.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            session.into(),
            self.room - 34.0,
        )
        .measured(Measure::PLAIN);
        let mut shown = Vec::with_capacity(of_run.len());
        for (nth, message) in of_run.iter().enumerate() {
            let ink = ink.of_item(nth, None);
            let mut content = Vec::new();
            for (at, part) in parts(message).into_iter().enumerate() {
                content.push(match part {
                    Part::Text(text) => {
                        let text = markdown(&text.into(), &ink, window, cx);
                        whole(vec![text], 0.0, palette.scale)
                    }
                    Part::Tools(calls) => {
                        let key = format!("{} {at}", message.id).into();
                        self.tools(key, &calls, &ink, window, cx)
                    }
                });
            }
            if !content.is_empty() {
                let gap = div().flex().flex_col().gap(px(8.0));
                shown.push(gap.children(content));
            }
        }
        let all = div().flex().flex_col().gap(px(10.0)).children(shown);
        self.selecting
            .in_area(all, |this: &mut Self| &mut this.selecting, cx)
    }

    /// Tool calls with nothing said between them, as one line that opens.
    fn tools(
        &self,
        key: SharedString,
        calls: &[Call],
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const TURNS: Duration = Duration::from_millis(200);
        const FOLDS: Duration = Duration::from_millis(220);
        const SIZE: f32 = 12.5;
        let palette = ink.palette;
        let is_open = self.open.contains(&key);
        let state = self.state.read(cx);
        let server = |slug: &str| state.server_name(&ink.session, slug);
        let agent = |id: &str| state.session(id).map(|session| session.title.clone());
        let lines = calls.iter().map(|call| {
            let names = Names {
                server: &server,
                agent: &agent,
            };
            let line = Line::of(&call.tool, &call.input, names).summary();
            let line = div()
                .flex()
                .min_w_0()
                .child(label(line).spacing(-0.005).cut());
            high(1.5 * SIZE, line, palette)
        });
        let lines = div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .w_full()
            .pt(px(6.0))
            .pl(px(14.0))
            .text_size(px(SIZE))
            .text_color(palette.low())
            .children(lines.collect::<Vec<_>>());
        let summary: SharedString = summary(calls).into();
        let shown = window.with_id(key.clone(), |window| {
            let target = if is_open { 1.0 } else { 0.0 };
            let turned = over(TURNS, easing::GLIDE);
            let turned = transition("arrow", target, turned, window, cx);
            let height = transition("height", target, over(FOLDS, easing::GLIDE), window, cx);
            let there = transition("fade", target, over(TURNS, easing::EASE), window, cx);
            let turn = key.clone();
            let head = pressable("head", summary.clone())
                .aria_expanded(is_open)
                .min_w_0()
                .gap(px(6.0))
                .text_size(px(SIZE))
                .text_color(palette.low())
                .child(label(summary).spacing(-0.005).cut())
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.ghost())
                        .child(icon(Icon::ChevronRight, 11.0).turned(90.0 * turned)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open.remove(&turn) {
                        this.open.insert(turn.clone());
                    }
                    cx.notify();
                }));
            let head = ringed(head, "head", 0.0, window, cx);
            let lines = lines.opacity(there).into_any_element();
            div()
                .child(
                    div()
                        .flex()
                        .pt(px(1.0))
                        .child(high(1.5 * SIZE, head, palette)),
                )
                .child(MotionReveal::new("lines", height, lines))
        });
        div().id(key).child(shown).into_any_element()
    }
}

impl Render for RunView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const NONE: &str = "No instructions provided.";
        self.selecting.texts.begin();
        let palette = palette(window, cx);
        let scene = Scene::new(palette, self.routines.known());
        let run = scene.book.run(&self.run).cloned();
        let routine = run
            .as_ref()
            .and_then(|run| scene.book.routine(&run.routine_id));
        let (Some(run), Some(routine)) = (&run, routine) else {
            return super::missing("Run not found.", palette);
        };
        let sent = panel(AROUND, palette)
            .child(panel_head("Instructions sent", None, palette))
            .child(told(&routine.instructions, NONE, self.room - 34.0, palette));
        div()
            .child(self.hero(run, routine, &scene, window, cx).mb(px(GAP)))
            .child(sent.mb(px(GAP)))
            .child(self.activity(run, palette, window, cx))
            .into_any_element()
    }
}
