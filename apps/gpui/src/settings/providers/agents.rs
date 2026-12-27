//! The agents that run as programs (`agents-section.tsx`).

use std::time::{Duration, Instant};

use fleetify_viewmodel::agents::Kind;
use fleetify_viewmodel::settings::providers::Scan;
use gpui::{div, prelude::*, px, Context, Entity, Subscription, Task, Window};
use tokio::sync::watch;

use super::agent_card::AgentCard;
use super::kit::{footnote, group_title, redrawn_by};
use crate::assets::Icon;
use crate::settings::parts::{button, Tones};
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph};

/// After this long away the user may have signed in or installed something.
const AWAY: Duration = Duration::from_secs(5);

pub struct Agents {
    state: Entity<AppState>,
    scan: watch::Receiver<Scan>,
    cards: Vec<(String, Entity<AgentCard>)>,
    /// Since when the user is in another window.
    left: Option<Instant>,
    _redrawn: Task<()>,
    _returns: Subscription,
}

impl Agents {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let setup = state.read(cx).setup.clone();
        setup.look(false);
        let scan = setup.scan();
        Self {
            _redrawn: redrawn_by(scan.clone(), cx),
            _returns: cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.left = Some(Instant::now());
                    return;
                }
                let away = this.left.take().map(|left| left.elapsed());
                let is_long = away.is_some_and(|away| away >= AWAY);
                if is_long {
                    this.look_again(cx);
                } else {
                    this.state.read(cx).setup.look(false);
                }
            }),
            state,
            scan,
            cards: Vec::new(),
            left: None,
        }
    }

    fn look_again(&self, cx: &mut Context<Self>) {
        self.state.read(cx).setup.look(true);
        for (_, card) in &self.cards {
            card.update(cx, |card, cx| card.look_for_python(cx));
        }
    }
}

impl Render for Agents {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let scan = self.scan.borrow();
        let (is_looking, has_failed) = (scan.is_running, scan.has_failed);
        let is_there = scan.agents.is_some() || has_failed;
        drop(scan);
        let agents = self.state.read(cx).lineup().agents.clone();
        if agents.is_empty() || !is_there {
            return div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .py(px(20.0))
                .text_size(px(13.0))
                .text_color(palette.low())
                .child(loader(14.0, palette.low()))
                .child(label("Loading agents…"));
        }
        let programs = agents.iter().filter(|agent| agent.spec.kind == Kind::Cli);
        let cards = programs.map(|agent| {
            let id = &agent.spec.id;
            let known = self.cards.iter().find(|(known, _)| known == id);
            let card = known.map(|(_, card)| card.clone()).unwrap_or_else(|| {
                let state = self.state.clone();
                cx.new(|cx| AgentCard::new(state, agent, window, cx))
            });
            (id.clone(), card)
        });
        self.cards = cards.collect();
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .mt(px(4.0))
            .mb(px(10.0))
            .child(group_title("CLI Agents", palette).mt_0().mb_0())
            .children(is_looking.then(|| loader(11.0, palette.dim())));
        let retry = has_failed.then(|| {
            let retry = button("Retry", Tones::still(palette), 6.0, true, window, cx)
                .gap(px(5.0))
                .py(px(3.0))
                .px(px(9.0))
                .text_size(px(12.0))
                .child(icon(Icon::RotateCw, 11.0))
                .child(label("Retry"))
                .on_click(cx.listener(|this, _, _, cx| this.look_again(cx)));
            let says = "Couldn't check which agents are installed and signed in.";
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(10.0))
                .text_size(px(12.0))
                .text_color(palette.med())
                .child(div().min_w_0().child(paragraph(says)))
                .child(retry)
        });
        let after = footnote(
            "Install buttons run npm install -g in the background. The Copy icon next to each \
             command lets you run it manually instead.",
            palette,
        );
        div()
            .child(title)
            .children(retry)
            .children(self.cards.iter().map(|(_, card)| card.clone()))
            .child(after)
    }
}
