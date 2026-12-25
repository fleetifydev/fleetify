//! The first set-up, a chat that asks the user what to use and how
//! (`onboarding/onboarding-chat.tsx`). The core writes it; this draws it.

mod check;
mod consent;
mod first;
mod github;
mod kit;
mod picker;
mod said;

use std::rc::Rc;
use std::time::{Duration, Instant};

use fleetify_client::Client;
use fleetify_host::agent_setup::AgentSetup;
use fleetify_host::first_setup::{FirstSetup, Needs};
use fleetify_host::ui_state::UiStateStore;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::first_setup::{Asks, Chat, Message};
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, BoxShadow, Context, Div, Entity,
    FocusHandle, FontWeight, MouseButton, Stateful, Task, Window,
};
use tokio::runtime::Handle;
use tokio::sync::watch;

use self::check::Check;
pub use self::consent::consent;
use self::first::First;
use self::github::{settled, GitHub};
use self::kit::{go_on, lit, unlit, Shape};
use self::picker::Picker;
pub use self::said::paragraphs;
use super::drag::Drag;
use super::way_in::to_middle;
use super::welcome::{lockup, Lockup};
use super::{Launch, LEAVES};
use crate::assets::Icon;
use crate::overlays::Overlays;
use crate::settings::appearance::modes;
use crate::settings::parts::line;
use crate::shell::Cancel;
use crate::state::{pick_theme, Core};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// How high the strip is that it is in the middle of.
pub const HEAD: f32 = 52.0;
/// How wide the chat is.
const WIDTH: f32 = 640.0;
const COMES: Duration = Duration::from_millis(520);

/// What the parts of the chat work with.
#[derive(Clone)]
struct Parts {
    setup: Rc<FirstSetup>,
    agent_setup: AgentSetup,
    client: Client,
    runtime: Handle,
    overlays: Entity<Overlays>,
}

pub struct SetUp {
    launch: Entity<Launch>,
    parts: Parts,
    agents: AgentsVm,
    remembered: UiStateStore,
    chat: watch::Receiver<Chat>,
    /// What was said when the chat last went to its end.
    messages: Vec<Message>,
    /// The chat is to go to its end once that is drawn.
    goes_down: bool,
    scroll: SmoothScroll,
    drag: Drag,
    picker: Option<Entity<Picker>>,
    check: Option<Entity<Check>>,
    first: Option<Entity<First>>,
    github: Option<Entity<GitHub>>,
    focus: FocusHandle,
    /// When it began to come in, until it is there, and when it began to go.
    since: Option<Instant>,
    leaves: Option<Instant>,
    _follows: Task<()>,
}

impl SetUp {
    pub fn new(
        launch: Entity<Launch>,
        core: &Core,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let setup = Rc::new(FirstSetup::new(Needs {
            account: core.account.clone(),
            client: core.client.clone(),
            services: core.services.clone(),
            agents: core.agents.clone(),
            setup: core.setup.clone(),
            github: core.github.clone(),
            started: core.started.clone(),
            runtime: core.runtime.clone(),
        }));
        let mut chat = setup.chat();
        let follows = cx.spawn_in(window, {
            let mut chat = chat.clone();
            async move |this, cx| {
                while chat.changed().await.is_ok() {
                    if this.update_in(cx, Self::follow).is_err() {
                        return;
                    }
                }
            }
        });
        chat.mark_unchanged();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            launch,
            parts: Parts {
                setup,
                agent_setup: core.setup.clone(),
                client: core.client.clone(),
                runtime: core.runtime.clone(),
                overlays: cx.new(|_| Overlays::default()),
            },
            agents: core.agents.clone(),
            remembered: core.remembered.clone(),
            chat,
            messages: Vec::new(),
            goes_down: false,
            scroll: SmoothScroll::default(),
            drag: Drag::default(),
            picker: None,
            check: None,
            first: None,
            github: None,
            focus,
            since: (!cx.reduce_motion()).then(Instant::now),
            leaves: None,
            _follows: follows,
        }
    }

    /// Makes what the message asks for that was just written.
    fn follow(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let messages = self.chat.borrow().messages.clone();
        if messages != self.messages {
            self.messages = messages;
            self.goes_down = true;
        }
        let asks = self.messages.last().and_then(Message::asks_now).cloned();
        let setup = &self.parts.setup;
        let is = |what: Asks| asks.as_ref() == Some(&what);
        if !is(Asks::Providers) {
            self.picker = None;
        } else if self.picker.is_none() {
            let setup = setup.clone();
            self.picker = Some(cx.new(|_| Picker::new(setup)));
        }
        if is(Asks::Check) && self.check.is_none() {
            let parts = self.parts.clone();
            self.check = Some(cx.new(|cx| Check::new(parts, cx)));
        }
        if !is(Asks::First) {
            self.first = None;
        } else if self.first.is_none() {
            let (setup, agents) = (setup.clone(), self.agents.clone());
            self.first = Some(cx.new(|cx| First::new(setup, agents, cx)));
        }
        if !is(Asks::GitHub) {
            self.github = None;
        } else if self.github.is_none() {
            let setup = setup.clone();
            self.github = Some(cx.new(|cx| GitHub::new(setup, cx)));
        }
        cx.notify();
    }

    /// What belongs under a message that is written.
    fn asked(
        &self,
        asks: &Asks,
        is_answered: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match asks {
            Asks::Check => self.check.clone().map(IntoElement::into_any_element),
            Asks::GitHub if is_answered => {
                let chat = self.chat.borrow();
                let connected = chat.github.as_ref()?.as_ref();
                Some(settled(connected, palette).into_any_element())
            }
            _ if is_answered => None,
            Asks::Providers => self.picker.clone().map(IntoElement::into_any_element),
            Asks::First => self.first.clone().map(IntoElement::into_any_element),
            Asks::GitHub => self.github.clone().map(IntoElement::into_any_element),
            Asks::Look => Some(self.look(palette, window, cx).into_any_element()),
            Asks::Sync(question) => {
                let choices = question.choices;
                Some(self.privacy(asks, choices, palette, window, cx))
            }
            Asks::Analytics => {
                let choices = fleetify_viewmodel::first_setup::words::ANALYTICS_CHOICES;
                Some(self.privacy(asks, choices, palette, window, cx))
            }
        }
    }

    fn privacy(
        &self,
        asks: &Asks,
        choices: [fleetify_viewmodel::first_setup::words::Choice; 2],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (setup, asks) = (self.parts.setup.clone(), asks.clone());
        let answer = move |is_on: bool, _: &mut Window, _: &mut App| setup.consent(&asks, is_on);
        consent(&choices, false, palette, window, cx, answer).into_any_element()
    }

    /// The themes to pick from.
    fn look(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const GOES_ON: Shape = Shape {
            height: 28.0,
            x: 14.0,
            radius: 6.0,
            gap: 5.0,
            size: 12.0,
        };
        let picked = self.remembered.get().theme;
        let remembered = self.remembered.clone();
        let pick = move |mode, window: &mut Window, cx: &mut App| {
            pick_theme(&remembered, mode, window, cx);
        };
        let colors = [palette.high(), hsla(palette.theme.color.surface.page)];
        let button =
            go_on(GOES_ON, 12.0, colors, window, cx).on_click(cx.listener(|this, _, _, _| {
                let mode = this.remembered.get().theme;
                this.parts.setup.pick_look(mode);
            }));
        div()
            .mt(px(12.0))
            .child(modes(picked, pick, palette, window, cx))
            .child(div().flex().justify_end().mt(px(12.0)).child(button))
    }

    /// The way into the app, once all is said.
    fn enter(
        &self,
        is_done: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const CHANGES: Duration = Duration::from_millis(250);
        const NAME: &str = "Enter Fleet";
        let hover = Hover::of("enter", window, cx);
        let is_on = is_done && hover.is_on(cx);
        let [fill, text] = if is_done {
            lit(palette)
        } else {
            unlit(palette).map(|color| color.opacity(0.55))
        };
        let edge = if is_done {
            fill
        } else {
            line(palette).opacity(0.55)
        };
        let fill = faded("enter fill", fill, CHANGES, window, cx);
        let text = faded("enter text", text, CHANGES, window, cx);
        let edge = faded("enter edge", edge, CHANGES, window, cx);
        let rises = crate::ui::motion::over(CHANGES, easing::EASE);
        let up =
            gpui_base::motion::transition("up", if is_on { 1.0 } else { 0.0 }, rises, window, cx);
        let shadows = is_done.then(|| {
            let mix = |from: f32, to: f32| from + (to - from) * up;
            let top = BoxShadow {
                inset: true,
                ..cast(gpui::white().opacity(mix(0.4, 0.5)), [0.0, 1.0], 0.0, 0.0)
            };
            let under = gpui::black().opacity(mix(0.4, 0.5));
            vec![cast(under, [0.0, mix(1.0, 4.0)], mix(2.0, 10.0), 0.0), top]
        });
        ringed(pressable(NAME, NAME), NAME, 9.0, window, cx)
            .on_hover(hover.listen())
            .relative()
            .top(px(-up))
            .w_full()
            .h(px(40.0))
            .justify_center()
            .gap(px(7.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_size(px(13.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .when_some(shadows, |button, shadows| button.shadow(shadows))
            .child(label(NAME))
            .child(icon(Icon::ArrowRight, 13.0).stroke(2.2))
            .when(!is_done, |button| button.cursor_not_allowed())
            .when(is_done, |button| {
                button.on_click(cx.listener(|this, _, _, cx| {
                    if this.leaves.is_none() {
                        this.parts.setup.finish();
                        this.leaves = Some(Instant::now());
                        this.launch.update(cx, Launch::set_up);
                        cx.notify();
                    }
                }))
            })
    }

    /// How much of it shows in this frame.
    fn shown(&mut self, window: &mut Window) -> f32 {
        if let Some(leaves) = self.leaves {
            let time = leaves.elapsed().as_secs_f32() / LEAVES.as_secs_f32();
            if time < 1.0 {
                window.request_animation_frame();
            }
            return 1.0 - curve(easing::LEAVE)(time.min(1.0));
        }
        let Some(since) = self.since else { return 1.0 };
        let time = since.elapsed().as_secs_f32() / COMES.as_secs_f32();
        if time >= 1.0 {
            self.since = None;
            return 1.0;
        }
        window.request_animation_frame();
        curve(easing::EMPHASIZED)(time)
    }

    /// Goes to the end of what is drawn before this.
    fn end(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !std::mem::take(&mut self.goes_down) {
            return None;
        }
        let (scroll, view) = (self.scroll.clone(), cx.entity_id());
        let go = move |_, window: &mut Window, cx: &mut App| {
            scroll.to_end();
            window.defer(cx, move |_, cx| cx.notify(view));
        };
        Some(canvas(go, |_, (), _, _| ()).absolute().size_0())
    }
}

impl Render for SetUp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let shown = self.shown(window);
        let is_done = self.chat.borrow().is_done;
        let messages = self.messages.clone();
        let mut bubbles = Vec::with_capacity(messages.len());
        for (nth, message) in messages.iter().enumerate() {
            let bubble = match message {
                Message::Answered(says) => said::answered(says, palette),
                Message::Said {
                    text,
                    written,
                    asks,
                    is_answered,
                } => {
                    let end = written.unwrap_or(text.len());
                    let says = said::said(&text[..end], written.is_some(), palette, cx);
                    let asks = asks.as_ref().filter(|_| written.is_none());
                    let asked = window.with_id(("asked", nth), |window| {
                        asks.and_then(|asks| self.asked(asks, *is_answered, palette, window, cx))
                    });
                    let asked = asked.map(|asked| div().id(("asked", nth)).child(asked));
                    div().child(says).children(asked)
                }
            };
            bubbles.push(said::coming(nth, bubble));
        }
        let chat = self
            .scroll
            .area("chat", window, cx)
            .flex()
            .flex_col()
            .pt(px(20.0))
            .px(px(28.0))
            .children(bubbles)
            .child(div().flex_none().h(px(24.0)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, _| this.parts.setup.finish_writing()),
            );
        let chat = self
            .scroll
            .with_thumb("set-up", chat, palette)
            .occlude()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(WIDTH));
        let end = self.end(cx);
        // The one that goes on into the app takes its place.
        let head = self
            .leaves
            .is_none()
            .then(|| lockup(Lockup::SMALL, palette));
        let leaves = self.leaves.filter(|_| !cx.reduce_motion());
        let goes = leaves.map(|since| to_middle(since.elapsed(), palette, window));
        let foot = div()
            .occlude()
            .flex_none()
            .w_full()
            .max_w(px(WIDTH))
            .px(px(28.0))
            .pb(px(28.0))
            .child(self.enter(is_done, palette, window, cx));
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .opacity(shown)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .h(px(HEAD))
                    .children(head),
            )
            .child(chat)
            .child(foot)
            .children(end);
        self.drag
            .by(div().id("set-up"))
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                this.parts
                    .overlays
                    .update(cx, |over, cx| over.close_top(cx));
            }))
            .absolute()
            .inset_0()
            .child(content)
            .children(goes)
            .child(self.parts.overlays.clone())
    }
}
