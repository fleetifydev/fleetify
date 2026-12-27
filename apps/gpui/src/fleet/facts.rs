//! What is known of a session, in a line after its name: on the bar of the
//! composer under the map, and over the session's page in front of the map
//! (`AgentFacts` in `fleet/fleet-tools.tsx`).

use std::path::PathBuf;
use std::time::Duration;

use fleetify_client::protocol::WindowStatus;
use fleetify_desktop::git;
use fleetify_desktop::system::on_the_clock;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::{Live, LiveTone};
use fleetify_viewmodel::fleet::control::{self, context_bar, Tone};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::text::model_name;
use fleetify_viewmodel::fleet::{branch, folder};
use fleetify_viewmodel::usage::UseLine;
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Div, Entity, FontWeight, Render, Stateful, Task,
    Window,
};
use gpui_base::motion::transition;

use super::control::parts::{alarm, error, state_sign};
use super::scene::{unix_now, Scene};
use super::{colored, AMBER, GREEN, RED};
use crate::assets::{mono, Icon};
use crate::settings::parts::filled;
use crate::theme::{palette, Palette};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::over;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How often git is asked what changed.
const ASKS: Duration = Duration::from_millis(500);
/// How long the context's meter takes to fill.
const FILLS: Duration = Duration::from_millis(400);

/// What git says of a session's folder.
#[derive(Default, PartialEq)]
struct Changes {
    branch: Option<String>,
    plus: i64,
    minus: i64,
}

#[derive(PartialEq)]
struct Known {
    tool: String,
    /// The branch it was made with.
    branch: Option<String>,
    files: usize,
    model: String,
    live: Option<Live>,
    used: Option<UseLine>,
    context: Option<control::Bar>,
}

pub struct Facts {
    scene: Entity<Scene>,
    /// The session it tells of.
    id: Option<String>,
    known: Option<Known>,
    /// The folder that git is asked about, and what it said.
    folder: Option<PathBuf>,
    changes: Changes,
    asking: Task<()>,
}

impl Facts {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |this, _, cx| this.look(cx)).detach();
        Self {
            scene,
            id: None,
            known: None,
            folder: None,
            changes: Changes::default(),
            asking: Task::ready(()),
        }
    }

    pub fn tell_of(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.id != id {
            self.id = id;
            self.look(cx);
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let scene = self.scene.read(cx);
        let session = self.id.as_ref().and_then(|id| scene.stage.session(id));
        let known = session.map(|session| {
            let chat = scene.chats.get(&session.id);
            let shown = chat.map(|chat| &chat.shown.snapshot);
            let usage = scene.state.read(cx).usage();
            let model = session.model_name.as_deref().unwrap_or_default();
            Known {
                tool: session.tool.clone(),
                branch: branch(session).map(str::to_owned),
                files: chat.map_or(0, |chat| chat.about().files),
                model: if model.is_empty() {
                    String::new()
                } else {
                    model_name(model)
                },
                live: shown.and_then(|shown| shown.live.clone()),
                used: usage.use_of(session, unix_now(), &on_the_clock),
                context: shown.and_then(|shown| shown.context).and_then(context_bar),
            }
        });
        let folder = session.and_then(|session| folder(session));
        let folder = folder.map(PathBuf::from);
        if self.folder != folder {
            self.changes = Changes::default();
            self.asking = Self::ask(folder.clone(), scene.state.read(cx).runtime.clone(), cx);
            self.folder = folder;
        }
        if self.known != known {
            self.known = known;
            cx.notify();
        }
    }

    /// Asks git what changed in `folder`, again and again.
    fn ask(
        folder: Option<PathBuf>,
        runtime: tokio::runtime::Handle,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let Some(folder) = folder else {
            return Task::ready(());
        };
        cx.spawn(async move |this, cx| loop {
            let asked = folder.clone();
            let answer = runtime.spawn(async move { git::working_diff(&asked).await });
            let Ok(answer) = answer.await else { return };
            let told = this.update(cx, |this, cx| {
                let changes = Changes {
                    branch: answer["branch"].as_str().map(str::to_owned),
                    plus: answer["plus"].as_i64().unwrap_or(0),
                    minus: answer["minus"].as_i64().unwrap_or(0),
                };
                if this.changes != changes {
                    this.changes = changes;
                    cx.notify();
                }
            });
            if told.is_err() {
                return;
            }
            cx.background_executor().timer(ASKS).await;
        })
    }

    /// What stands before the session's name: how it stands, or its program's
    /// logo once it is done.
    pub fn lead(&self, state: NodeState, palette: Palette, cx: &App) -> AnyElement {
        let tool = self.known.as_ref().map(|known| &known.tool);
        match tool.filter(|tool| state == NodeState::Done && !tool.is_empty()) {
            Some(tool) => sixteen(logo(tool.clone(), 14.0)),
            None => sixteen(state_sign(state, 13.0, palette, cx)),
        }
    }

    /// What it does at the moment, how much of a plan it used, and how full its
    /// context is, whose parts are `gap` apart.
    pub fn now(&self, gap: f32, palette: Palette, window: &mut Window, cx: &mut App) -> Now {
        let Some(known) = &self.known else {
            return Now::default();
        };
        let live = known.live.as_ref().map(|live| {
            let color = match live.tone {
                LiveTone::Info => palette.dim(),
                LiveTone::Warning => colored(AMBER),
                LiveTone::Error => error(palette),
            };
            titled(div().id("live"), live.text.clone())
                .flex()
                .min_w_0()
                .text_color(color)
                .child(label(live.text.clone()).cut())
        });
        let used = known.used.as_ref().map(|used| {
            let color = match used.status {
                WindowStatus::Warning => colored(AMBER),
                WindowStatus::Limited => error(palette),
                WindowStatus::Ok => palette.ghost(),
            };
            titled(div().id("use"), used.title.clone())
                .flex_none()
                .text_color(color)
                .child(label(used.text.clone()))
        });
        let context = known.context.as_ref();
        let context = context.map(|context| meter(context, gap, palette, window, cx));
        Now {
            live,
            used,
            context,
        }
    }
}

/// The facts that change from one moment to the next.
#[derive(Default)]
pub struct Now {
    pub live: Option<Stateful<Div>>,
    pub used: Option<Stateful<Div>>,
    pub context: Option<Stateful<Div>>,
}

impl Render for Facts {
    /// The branch, what changed, the model, the use and the context.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let line = div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(10.0))
            .text_size(px(11.5))
            .line_height(px(17.25))
            .text_color(palette.ghost());
        let Some(known) = &self.known else {
            return line;
        };
        let branch = self.changes.branch.as_ref().or(known.branch.as_ref());
        let branch = branch.map(|branch| {
            titled(div().id("branch"), branch.clone())
                .flex()
                .min_w(px(96.0))
                .max_w(px(300.0))
                .items_center()
                .gap(px(4.0))
                .font_family(mono(cx))
                .text_size(px(11.0))
                .line_height(px(16.5))
                .child(div().flex_none().child(icon(Icon::GitBranch, 11.0)))
                .child(div().flex().min_w_0().child(label(branch.clone()).cut()))
        });
        let Changes { plus, minus, .. } = self.changes;
        let changed = (plus > 0 || minus > 0).then(|| {
            let count = |text: String, color| {
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colored(color))
                    .child(label(text).tabular())
            };
            div()
                .flex()
                .flex_none()
                .gap(px(8.0))
                .child(count(format!("+{plus}"), GREEN))
                .child(count(format!("−{minus}"), RED))
        });
        let word = |text: String| div().flex_none().child(label(text));
        let files = (known.files > 0).then(|| {
            let s = if known.files == 1 { "" } else { "s" };
            word(format!("{} file{s}", known.files))
        });
        let model = (!known.model.is_empty()).then(|| word(known.model.clone()));
        let now = self.now(4.0, palette, window, cx);
        line.children(branch)
            .children(changed)
            .children(files)
            .children(model)
            .children(now.live)
            .children(now.used)
            .children(now.context)
    }
}

/// Something in the middle of 16×16.
fn sixteen(shown: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .child(shown)
        .into_any_element()
}

/// How full the context is (`ContextMeter`).
fn meter(
    context: &control::Bar,
    gap: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    const LONG: f32 = 26.0;
    let calls = alarm(context.tone, palette);
    let part = context.share as f32 / 100.0;
    let part = transition("context", part, over(FILLS, easing::EASE), window, cx);
    let color = calls.unwrap_or_else(|| palette.dim());
    let fill = calls.unwrap_or_else(|| palette.low());
    debug_assert!(context.tone != Tone::Active);
    let meter = div().id("context");
    let meter = match &context.title {
        Some(title) => titled(meter, title.clone()),
        None => meter,
    };
    meter
        .flex()
        .flex_none()
        .items_center()
        .gap(px(gap))
        .font_family(mono(cx))
        .text_size(px(10.5))
        .line_height(px(15.75))
        .text_color(color)
        .child(label("ctx"))
        .child(
            div()
                .w(px(LONG))
                .h(px(3.0))
                .rounded(px(2.0))
                .overflow_hidden()
                .bg(filled(palette))
                .child(div().h_full().w(px(LONG * part)).rounded(px(2.0)).bg(fill)),
        )
        .child(label(context.value.clone()))
}
