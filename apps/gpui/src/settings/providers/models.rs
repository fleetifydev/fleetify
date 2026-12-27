//! The providers that are reached with a key, and local models
//! (`models-section.tsx`).

use fleetify_host::provider_health::ProviderHealth;
use fleetify_viewmodel::agents::{Agent, Kind};
use gpui::{div, prelude::*, px, AnyView, Context, Div, Entity, EventEmitter, Window};
use std::sync::Arc;

use super::cloudflare::CloudflareCard;
use super::kit::{footnote, group_title};
use super::ollama::OllamaCard;
use super::provider_card::ProviderCard;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::text::label;

pub const CLOUDFLARE: &str = "cloudflare-workers-ai";

/// The key of a card's provider is another now, or gone.
pub struct KeyChanged;

pub struct Models {
    state: Entity<AppState>,
    health: Arc<ProviderHealth>,
    cards: Vec<(String, AnyView)>,
    /// The providers, and whether each had a key when they were last checked.
    checked: Vec<(String, bool)>,
}

impl Models {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| {
            this.check(false, cx);
            cx.notify();
        })
        .detach();
        let core = state.read(cx);
        let health = ProviderHealth::new(
            core.client.clone(),
            core.services.clone(),
            core.runtime.clone(),
        );
        let mut this = Self {
            state,
            health: Arc::new(health),
            cards: Vec::new(),
            checked: Vec::new(),
        };
        this.check(false, cx);
        this
    }

    /// Asks how the providers stand, if there is something new to ask or
    /// `anyway`.
    fn check(&mut self, anyway: bool, cx: &Context<Self>) {
        let agents = &self.state.read(cx).lineup().agents;
        let providers = agents.iter().filter(|tile| tile.spec.kind != Kind::Cli);
        let now: Vec<_> = providers
            .map(|tile| (tile.spec.id.clone(), tile.has_key))
            .collect();
        if !now.is_empty() && (anyway || now != self.checked) {
            self.checked = now;
            self.health.check(agents);
        }
    }

    fn heard<C: EventEmitter<KeyChanged> + Render>(
        &self,
        card: Entity<C>,
        cx: &mut Context<Self>,
    ) -> AnyView {
        cx.subscribe(&card, |this, _, _: &KeyChanged, cx| this.check(true, cx))
            .detach();
        card.into()
    }

    /// The card of a provider: the one it has, else a new one.
    fn card(&self, tile: &Agent, window: &mut Window, cx: &mut Context<Self>) -> AnyView {
        let id = &tile.spec.id;
        if let Some((_, card)) = self.cards.iter().find(|(known, _)| known == id) {
            return card.clone();
        }
        let (state, health) = (self.state.clone(), self.health.clone());
        if tile.spec.kind == Kind::LocalHttp {
            let card = cx.new(|cx| OllamaCard::new(state, health, tile, window, cx));
            self.heard(card, cx)
        } else if id == CLOUDFLARE {
            let card = cx.new(|cx| CloudflareCard::new(state, tile, window, cx));
            self.heard(card, cx)
        } else {
            let card = cx.new(|cx| ProviderCard::new(state, &health, tile, window, cx));
            self.heard(card, cx)
        }
    }
}

impl Render for Models {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = self.state.read(cx).lineup().agents.clone();
        if agents.is_empty() {
            return div()
                .flex()
                .py(px(20.0))
                .text_size(px(13.0))
                .text_color(palette.low())
                .child(label("Loading models…"));
        }
        let is = |tile: &&Agent, kind, is_cloudflare| {
            tile.spec.kind == kind && (tile.spec.id == CLOUDFLARE) == is_cloudflare
        };
        let keyed = agents.iter().filter(|tile| is(tile, Kind::Api, false));
        let cloudflare = agents.iter().filter(|tile| is(tile, Kind::Api, true));
        let local = agents
            .iter()
            .filter(|tile| is(tile, Kind::LocalHttp, false));
        let mut cards = Vec::new();
        let mut group = |tiles: Vec<&Agent>, page: Div, cx: &mut Context<Self>| {
            tiles.into_iter().fold(page, |page, tile| {
                let card = self.card(tile, window, cx);
                cards.push((tile.spec.id.clone(), card.clone()));
                page.child(card)
            })
        };
        let page = div().child(group_title("API Providers", palette));
        let page = group(keyed.chain(cloudflare).collect(), page, cx);
        let page = page.child(group_title("Local Models", palette).mt(px(22.0)));
        let page = group(local.collect(), page, cx);
        self.cards = cards;
        page.child(footnote(
            "Keys are stored in your OS keychain — never on disk, never sent to Fleetify servers.",
            palette,
        ))
    }
}
