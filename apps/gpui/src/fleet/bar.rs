//! The bar on the composer under the map: who a message goes to, what can be
//! done with them, and the keys that do something now (`ActionBar` and
//! `AgentFacts` in `fleet/fleet-tools.tsx`).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_content::directives::{strip_directives, strip_streaming};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::Block;
use fleetify_viewmodel::fleet::bar::{Bar, BarAct, BarDeed, BarLook, Exchange, Head, Prompt, Who};
use fleetify_viewmodel::fleet::control::ActLook;
use gpui::{
    canvas, div, prelude::*, px, Animation, AnimationExt as _, App, Bounds, ClickEvent, Context,
    Div, Entity, FontWeight, Hsla, MouseButton, Pixels, SharedString, Stateful, Window,
};

use super::control::parts::{key_chip, named};
use super::facts::Facts;
use super::menu;
use super::overlay::mark;
use super::peek::Peek;
use super::scene::Scene;
use super::{colored, AMBER, RED};
use crate::assets::{mono, system_ui, Icon};
use crate::chat::transcript::TranscriptView;
use crate::settings::parts::filled;
use crate::theme::{curve, hsla, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const COMES: Duration = Duration::from_millis(200);
const FADES: Duration = Duration::from_millis(120);

pub struct Toolbar {
    pub(super) scene: Entity<Scene>,
    bar: Option<Bar>,
    /// What is known of the session it is about.
    facts: Entity<Facts>,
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
            facts: cx.new(|cx| Facts::new(scene.clone(), cx)),
            scene,
            bar: None,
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
        let session = scene.stage.selection.session().filter(|_| is_of_session);
        let session = session.and_then(|id| scene.stage.session(id));
        let id = session.map(|session| session.id.clone());
        self.facts.update(cx, |facts, cx| facts.tell_of(id, cx));
        if self.bar != bar {
            if !matches!(&bar, Some(Bar { head: Some(head), .. }) if head.who == Who::Fleet { all: None })
            {
                self.peek = Peek::default();
            }
            self.bar = bar;
            cx.notify();
        }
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
        let lead = match &head.who {
            Who::Fleet { .. } => Some(mark(14.0, palette.high()).into_any_element()),
            Who::Picks => None,
            Who::Session(state) => Some(self.facts.read(cx).lead(*state, palette, cx)),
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
        let details = match &head.who {
            Who::Fleet { all: None } => Some(self.line(palette, window, cx)),
            Who::Fleet { all: Some(count) } => {
                let says = format!("Your message goes to every working agent ({count})");
                Some(small(says).into_any_element())
            }
            Who::Session(_) => Some(self.facts.clone().into_any_element()),
            Who::Picks => None,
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
                let session = this.scene.read(cx).stage.selection.session();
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
