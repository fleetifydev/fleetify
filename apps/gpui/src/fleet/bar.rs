//! The bar on the composer under the map: who a message goes to, what can be
//! done with them, and the keys that do something now (`ActionBar` and
//! `AgentFacts` in `fleet/fleet-tools.tsx`).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::WindowStatus;
use fleetify_content::directives::{strip_directives, strip_streaming};
use fleetify_desktop::git;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::{Block, Live, LiveTone};
use fleetify_viewmodel::fleet::bar::{Bar, BarAct, BarDeed, BarLook, Exchange, Head, Prompt, Who};
use fleetify_viewmodel::fleet::control::{self, context_bar, ActLook, Tone};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::text::model_name;
use fleetify_viewmodel::usage::UseLine;
use gpui::{
    canvas, div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, Bounds, ClickEvent,
    Context, Div, Entity, FontWeight, Hsla, MouseButton, Pixels, SharedString, Stateful, Task,
    Window,
};
use gpui_base::motion::transition;

use super::control::parts::{alarm, error, key_chip, named, state_sign};
use super::island::on_the_clock;
use super::menu;
use super::overlay::mark;
use super::peek::Peek;
use super::scene::{unix_now, Scene};
use super::{colored, AMBER, GREEN, RED};
use crate::assets::{mono, system_ui, Icon};
use crate::chat::transcript::TranscriptView;
use crate::settings::parts::filled;
use crate::theme::{curve, hsla, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How often git is asked what changed.
const ASKS: Duration = Duration::from_millis(500);
const COMES: Duration = Duration::from_millis(200);
const FADES: Duration = Duration::from_millis(120);
/// How long the context's meter takes to fill.
const FILLS: Duration = Duration::from_millis(400);

/// What git says of a session's folder.
#[derive(Default, PartialEq)]
struct Changes {
    branch: Option<String>,
    plus: i64,
    minus: i64,
}

/// What stands after the name of a session.
#[derive(PartialEq)]
struct Facts {
    id: String,
    tool: String,
    /// The branch it was made with.
    branch: Option<String>,
    files: usize,
    model: String,
    live: Option<Live>,
    used: Option<UseLine>,
    context: Option<control::Bar>,
}

pub struct Toolbar {
    pub(super) scene: Entity<Scene>,
    bar: Option<Bar>,
    facts: Option<Facts>,
    /// The folder that git is asked about, and what it said.
    folder: Option<PathBuf>,
    changes: Changes,
    asking: Task<()>,
    /// What was said last between the user and Fleet.
    pub(super) exchange: Exchange,
    pub(super) peek: Peek,
    /// Where the button is that opens the menu.
    more: Rc<Cell<Bounds<Pixels>>>,
}

impl Toolbar {
    pub fn new(
        scene: Entity<Scene>,
        transcript: &Entity<TranscriptView>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&scene, |this, _, cx| this.look(cx)).detach();
        cx.observe(transcript, |this, transcript, cx| {
            this.listen(&transcript, cx);
        })
        .detach();
        let mut this = Self {
            scene,
            bar: None,
            facts: None,
            folder: None,
            changes: Changes::default(),
            asking: Task::ready(()),
            exchange: Exchange::default(),
            peek: Peek::default(),
            more: Rc::default(),
        };
        this.listen(transcript, cx);
        this.look(cx);
        this
    }

    /// Takes what was said in Fleet's own chat.
    fn listen(&mut self, transcript: &Entity<TranscriptView>, cx: &mut Context<Self>) {
        let exchange = without_directives(Exchange::of(transcript.read(cx).transcript()));
        if self.exchange == exchange {
            return;
        }
        let has_spoken = exchange.asked.is_some() || exchange.reply.is_some();
        if exchange.is_empty() {
            self.peek = Peek::default();
        }
        self.exchange = exchange;
        self.scene
            .update(cx, |scene, cx| scene.set_spoken(has_spoken, cx));
        cx.notify();
    }

    /// Takes what the map shows now.
    fn look(&mut self, cx: &mut Context<Self>) {
        let scene = self.scene.read(cx);
        let bar = scene.bar();
        let is_of_session = bar
            .as_ref()
            .and_then(|bar| bar.head.as_ref())
            .is_some_and(|head| matches!(head.who, Who::Session(_)));
        let session = scene.selection.session().filter(|_| is_of_session);
        let session = session.and_then(|id| scene.session(id));
        let facts = session.map(|session| {
            let chat = scene.chats.get(&session.id);
            let shown = chat.map(|chat| &chat.shown.snapshot);
            let usage = scene.state.read(cx).usage();
            let model = session.model_name.as_deref().unwrap_or_default();
            Facts {
                id: session.id.clone(),
                tool: session.tool.clone(),
                branch: menu::branch(session),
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
        let folder = session.and_then(|session| menu::folder(session));
        let folder = folder.map(PathBuf::from);
        if self.folder != folder {
            self.changes = Changes::default();
            self.asking = Self::ask(folder.clone(), scene.state.read(cx).runtime.clone(), cx);
            self.folder = folder;
        }
        if self.bar != bar || self.facts != facts {
            if !matches!(&bar, Some(Bar { head: Some(head), .. }) if head.who == Who::Fleet { all: None })
            {
                self.peek = Peek::default();
            }
            self.bar = bar;
            self.facts = facts;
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
}

/// The same without what Fleet writes for the app to carry out.
fn without_directives(mut exchange: Exchange) -> Exchange {
    if let Some(live) = exchange.live.take() {
        let live = strip_streaming(&live);
        exchange.is_thinking = live.is_empty();
        exchange.live = (!live.is_empty()).then_some(live);
    }
    if let Some(reply) = &mut exchange.reply {
        let has_some = |block: &Block| block.text().is_some_and(|text| text.contains("[["));
        if reply.content.iter().any(has_some) {
            for block in &mut Arc::make_mut(reply).content {
                if let Block::Text { text } = block {
                    *text = strip_directives(text);
                }
            }
        }
    }
    exchange
}

// ── How it looks ──

/// A key to press, in words or with the system's signs. The page's own font
/// has no arrows but those up and down.
fn key_text(key: &str, cx: &App) -> Div {
    let key = named(key);
    let is_sign = |c: char| !c.is_ascii() && !matches!(c, '↑' | '↓' | '−' | '–');
    let mut runs: Vec<(bool, String)> = Vec::new();
    for letter in key.chars() {
        match runs.last_mut() {
            Some((signs, run)) if *signs == is_sign(letter) => run.push(letter),
            _ => runs.push((is_sign(letter), letter.to_string())),
        }
    }
    let system = system_ui(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .font_weight(FontWeight::SEMIBOLD)
        .children(runs.into_iter().map(move |(is_sign, run)| {
            div()
                .when(is_sign, |sign| sign.font_family(system.clone()))
                .child(label(run))
        }))
}

/// The keys that do something now, on one quiet line.
fn key_line(keys: &[Prompt], palette: Palette, cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap_x(px(14.0))
        .gap_y(px(2.0))
        .px(px(2.0))
        .text_size(px(11.0))
        .line_height(px(16.5))
        .text_color(palette.ghost())
        .children(keys.iter().map(|(key, does)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .child(key_text(key, cx).text_color(palette.dim()))
                .child(label(SharedString::from(does.clone().into_owned())))
        }))
}

/// Something to press on the bar, whose colours fade.
struct Look {
    rest: Hsla,
    hovered: Hsla,
    wash: Hsla,
    hovered_wash: Hsla,
}

fn pressed(
    id: impl Into<gpui::ElementId>,
    title: impl Into<SharedString>,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (id, title) = (id.into(), title.into());
    window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let (color, wash) = if hover.is_on(cx) {
            (look.hovered, look.hovered_wash)
        } else {
            (look.rest, look.wash)
        };
        let color = faded("color", color, FADES, window, cx);
        let wash = faded("wash", wash, FADES, window, cx);
        let button = titled(pressable(id, title.clone()), title);
        ringed(button, "focus", 6.0, window, cx)
            .flex_none()
            .rounded(px(6.0))
            .text_color(color)
            .bg(wash)
            .on_hover(hover.listen())
            // The keyboard stays where it is.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    })
}

impl Toolbar {
    fn does(
        &self,
        id: impl Into<gpui::ElementId>,
        act: &BarAct,
        look: &Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let does = act.does.clone();
        let title = act.key.as_ref().map_or_else(
            || act.title(),
            |key| format!("{} ({})", act.label, named(key)),
        );
        let pressed = pressed(id, title, look, window, cx);
        pressed.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            // The second press of a double click confirms nothing.
            let confirms = does == BarDeed::StopAll && this.scene.read(cx).confirms_stop;
            if confirms && event.click_count() > 1 {
                return;
            }
            let does = does.clone();
            this.scene
                .update(cx, |scene, cx| scene.carry_bar(does, window, cx));
        }))
    }

    /// Who a message goes to. The cross lets go of them.
    fn token(
        &self,
        head: &Head,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lead = match (&head.who, &self.facts) {
            (Who::Fleet { .. }, _) => Some(mark(14.0, palette.high()).into_any_element()),
            (Who::Picks, _) => None,
            (Who::Session(NodeState::Done), Some(facts)) if !facts.tool.is_empty() => {
                Some(sixteen(logo(facts.tool.clone(), 14.0)))
            }
            (Who::Session(state), _) => Some(sixteen(state_sign(*state, 13.0, palette, cx))),
        };
        let title = if matches!(head.who, Who::Session(_)) {
            "Talk to Fleet again (Esc)"
        } else {
            "Clear (Esc)"
        };
        let clear = palette.high().opacity(0.1);
        let look = Look {
            rest: palette.dim(),
            hovered: palette.high(),
            wash: clear.opacity(0.0),
            hovered_wash: clear,
        };
        let cross = pressed("let go", title, &look, window, cx)
            .size(px(18.0))
            .rounded(px(5.0))
            .justify_center()
            .child(icon(Icon::X, 11.0).stroke(2.4))
            .on_click(cx.listener(|this, _, window, cx| {
                this.scene
                    .update(cx, |scene, cx| scene.talk_to_fleet_again(window, cx));
            }));
        let token = div()
            .id("to")
            .flex()
            .flex_none()
            .items_center()
            .h(px(24.0))
            .max_w(px(260.0))
            .gap(px(6.0))
            .pl(px(7.0))
            .pr(px(3.0))
            .rounded(px(7.0))
            .bg(filled(palette))
            .text_size(px(12.5))
            .line_height(px(18.75))
            .text_color(palette.high())
            .children(lead)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label(head.title.clone()).cut()),
            )
            .child(cross);
        if matches!(head.who, Who::Session(_)) {
            titled(token, format!("Messages go to {}", head.title))
        } else {
            token
        }
    }

    /// The branch, what changed, the model, the use and the context.
    fn facts(&self, facts: &Facts, palette: Palette, window: &mut Window, cx: &mut App) -> Div {
        let branch = self.changes.branch.as_ref().or(facts.branch.as_ref());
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
        let files = (facts.files > 0).then(|| {
            let s = if facts.files == 1 { "" } else { "s" };
            word(format!("{} file{s}", facts.files))
        });
        let model = (!facts.model.is_empty()).then(|| word(facts.model.clone()));
        let live = facts.live.as_ref().map(|live| {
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
        let used = facts.used.as_ref().map(|used| {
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
        let context = facts.context.as_ref();
        let context = context.map(|context| meter(context, palette, window, cx));
        div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(10.0))
            .text_size(px(11.5))
            .line_height(px(17.25))
            .text_color(palette.ghost())
            .children(branch)
            .children(changed)
            .children(files)
            .children(model)
            .children(live)
            .children(used)
            .children(context)
    }

    /// Who the bar is about, and what is known of them.
    fn top(
        &self,
        head: &Head,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let small = |text: String| {
            div()
                .flex_none()
                .text_size(px(11.5))
                .line_height(px(17.25))
                .text_color(palette.ghost())
                .child(label(text))
        };
        let token = self.token(head, palette, window, cx).into_any_element();
        let sub = head.sub.clone().map(small);
        let details = match (&head.who, &self.facts) {
            (Who::Fleet { all: None }, _) => Some(self.line(palette, window, cx)),
            (Who::Fleet { all: Some(count) }, _) => {
                let says = format!("Your message goes to every working agent ({count})");
                Some(small(says).into_any_element())
            }
            (Who::Session(_), Some(facts)) => {
                Some(self.facts(facts, palette, window, cx).into_any_element())
            }
            _ => None,
        };
        let has_line = matches!(head.who, Who::Fleet { all: None });
        let gap = (!has_line).then(|| div().flex_1().min_w(px(8.0)));
        let more = matches!(head.who, Who::Session(_)).then(|| self.more(palette, window, cx));
        div()
            .flex()
            .items_center()
            .h(px(26.0))
            .min_w_0()
            .gap(px(10.0))
            .child(token)
            .children(sub)
            .children(details)
            .children(gap)
            .children(more)
    }

    /// What else can be done with the session: its card's menu.
    fn more(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let look = Look {
            rest: palette.dim(),
            hovered: palette.high(),
            wash: filled(palette).opacity(0.0),
            hovered_wash: filled(palette),
        };
        let place = self.more.clone();
        let button = pressed("more", "More (right-click a card)", &look, window, cx)
            .size(px(24.0))
            .justify_center()
            .child(icon(Icon::Ellipsis, 14.0))
            .on_click(cx.listener(|this, _, window, cx| {
                let session = this.scene.read(cx).selection.session();
                if let Some(id) = session.map(str::to_owned) {
                    let button = this.more.get();
                    let at = gpui::point(button.right(), button.top() - px(6.0));
                    menu::open_up(&this.scene, id, at, window, cx);
                }
            }));
        let noted = canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| ());
        div()
            .relative()
            .flex_none()
            .child(noted.absolute().inset_0())
            .child(button)
    }

    /// What the agent asks, beside the buttons that answer it.
    fn asks(
        &self,
        bar: &Bar,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if bar.answers.is_empty() {
            return None;
        }
        let amber = colored(AMBER);
        let ask = bar.ask.clone().map(|ask| {
            titled(div().id("ask"), ask.clone())
                .flex()
                .min_w_0()
                .font_family(mono(cx))
                .text_size(px(11.5))
                .line_height(px(17.25))
                .text_color(palette.med())
                .child(label(crate::ui::text::closed_up(&ask)).cut())
        });
        let answers = bar.answers.iter().enumerate().map(|(nth, act)| {
            let high = palette.high();
            let under = hsla(palette.theme.color.surface.sidebar);
            let filled = filled(palette);
            let is_primary = act.look == BarLook::Usual(ActLook::Primary);
            let look = match act.look {
                BarLook::Usual(ActLook::Primary) => Look {
                    rest: under,
                    hovered: under,
                    wash: high,
                    hovered_wash: high.opacity(0.88),
                },
                BarLook::Tint => Look {
                    rest: high,
                    hovered: high,
                    wash: filled,
                    hovered_wash: filled,
                },
                BarLook::Usual(tone) => Look {
                    rest: palette.med(),
                    hovered: if tone == ActLook::Danger {
                        colored(RED)
                    } else {
                        high
                    },
                    wash: filled.opacity(0.0),
                    hovered_wash: filled,
                },
            };
            let key = act.key.as_ref().map(|key| {
                let chip = key_chip(key, palette, cx);
                if is_primary {
                    chip.border_color(under.opacity(0.4)).text_color(under)
                } else {
                    chip.bg(hsla(palette.theme.color.surface.card))
                }
            });
            self.does(("answer", nth), act, &look, window, cx)
                .h(px(24.0))
                .px(px(8.0))
                .gap(px(6.0))
                .text_size(px(11.5))
                .line_height(px(17.25))
                .child(label(act.label.clone()))
                .children(key)
                .into_any_element()
        });
        let answers: Vec<_> = answers.collect();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .min_h(px(30.0))
                .py(px(3.0))
                .pl(px(10.0))
                .pr(px(3.0))
                .rounded(px(8.0))
                .bg(amber.opacity(0.07))
                .shadow(vec![palette.ring(amber.opacity(0.22), true)])
                .children(ask)
                .child(div().flex_1().min_w(px(8.0)))
                .children(answers),
        )
    }

    /// What can be done, and the keys.
    fn low(
        &self,
        bar: &Bar,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if bar.acts.is_empty() && bar.keys.is_empty() {
            return None;
        }
        let acts: Vec<_> = bar
            .acts
            .iter()
            .enumerate()
            .map(|(nth, act)| {
                let is_danger = act.look == BarLook::Usual(ActLook::Danger);
                let look = Look {
                    rest: palette.dim(),
                    hovered: if is_danger {
                        colored(RED)
                    } else {
                        palette.high()
                    },
                    wash: filled(palette).opacity(0.0),
                    hovered_wash: filled(palette),
                };
                let key = act.key.as_ref();
                let key = key.map(|key| key_text(key, cx).text_color(palette.ghost()));
                self.does(("act", nth), act, &look, window, cx)
                    .h(px(24.0))
                    .px(px(8.0))
                    .gap(px(6.0))
                    .text_size(px(13.0))
                    .line_height(px(19.5))
                    .child(label(act.label.clone()))
                    .children(key)
            })
            .collect();
        let has_acts = !acts.is_empty();
        let keys = (!bar.keys.is_empty()).then(|| {
            let line = key_line(&bar.keys, palette, cx);
            line.when(has_acts, |line| line.ml(px(8.0)))
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(4.0))
                .gap_y(px(2.0))
                .min_h(px(24.0))
                .ml(px(-8.0))
                .children(acts)
                .children(keys),
        )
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
        .gap(px(4.0))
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

impl Render for Toolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::palette(window, cx);
        let Some(bar) = self.bar.take() else {
            return div().into_any_element();
        };
        let head = bar.head.as_ref();
        let top = head.map(|head| self.top(head, palette, window, cx));
        let asks = self.asks(&bar, palette, window, cx);
        let low = self.low(&bar, palette, window, cx);
        let only_keys = head.is_none();
        self.bar = Some(bar);
        let coming = Animation::new(COMES).with_easing(curve(easing::EASE));
        div()
            .id("fleet-bar")
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(9.0))
            .map(|bar| match only_keys {
                true => bar.px(px(12.0)),
                false => bar.px(px(10.0)).pb(px(2.0)),
            })
            .children(top)
            .children(asks)
            .children(low)
            .with_animation("in", coming, |bar, time| bar.opacity(time))
            .into_any_element()
    }
}
