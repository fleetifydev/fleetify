//! Settings → Remote: the user's servers (`settings/remote-section.tsx`).

mod card;
mod details;
mod dialog;
mod kit;
mod menu;

use std::collections::{HashMap, HashSet};

use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, ElementId, Entity, FontWeight, Window,
};

use self::card::Card;
use self::dialog::ServerDialog;
use self::kit::{error_box, pressed_by, rounded, Kind};
use crate::assets::Icon;
use crate::remote::RemoteServers;
use crate::settings::parts::{line, strong_line};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

pub struct Remote {
    state: Entity<AppState>,
    servers: Entity<RemoteServers>,
    /// The hosts of the user's ssh config.
    hosts: Vec<String>,
    /// What each server's card knows besides the server.
    cards: HashMap<String, Card>,
}

impl Remote {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let servers = state.read(cx).remote.clone();
        cx.observe(&servers, |this, servers, cx| {
            let known = servers.read(cx).known();
            this.cards.retain(|id, _| known.get(id).is_some());
            cx.notify();
        })
        .detach();
        servers.update(cx, RemoteServers::read);
        let asked = servers.read(cx).hosts();
        cx.spawn(async move |this, cx| {
            // Without an ssh config there is nothing to offer.
            let Ok(hosts) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.hosts = hosts.into_iter().map(|host| host.alias).collect();
                cx.notify();
            });
        })
        .detach();
        Self {
            state,
            servers,
            hosts: Vec::new(),
            cards: HashMap::new(),
        }
    }

    /// Asks for a new server, at the host `alias` where there is one.
    fn add(&mut self, alias: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        let dialog = cx.new(|cx| ServerDialog::new(state, None, alias, window, cx));
        self.open(&dialog, window, cx);
    }

    /// Changes the server `id`.
    fn edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        let Some(server) = self.servers.read(cx).known().get(id).cloned() else {
            return;
        };
        let dialog = cx.new(|cx| ServerDialog::new(state, Some(&server), None, window, cx));
        self.open(&dialog, window, cx);
    }

    fn open(&self, dialog: &Entity<ServerDialog>, window: &mut Window, cx: &mut Context<Self>) {
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_dialog(dialog, window, cx));
    }

    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "Run agents on your servers, or let agents here work on them.";
        let add = pressed_by("Add server", Kind::Primary, true, window, cx)
            .child(icon(Icon::Plus, 14.0))
            .child(label("Add server"))
            .on_click(cx.listener(|this, _, window, cx| this.add(None, window, cx)));
        div()
            .flex()
            .items_start()
            .gap(px(12.0))
            .mb(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pt(px(5.0))
                    .text_size(px(13.0))
                    .line_height(relative(1.55))
                    .text_color(palette.low())
                    .child(paragraph(ABOUT)),
            )
            .child(add)
    }

    /// The hosts of the ssh config that aren't saved yet.
    fn found(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let known = self.servers.read(cx).known().all();
        let saved: HashSet<_> = known
            .iter()
            .filter_map(|server| server.setup.ssh_alias.as_ref())
            .collect();
        let hosts = self.hosts.iter().filter(|host| !saved.contains(host));
        let hosts: Vec<_> = hosts.cloned().collect();
        if hosts.is_empty() {
            return None;
        }
        let hosts: Vec<_> = hosts
            .into_iter()
            .map(|host| {
                let name = format!("Add {host}");
                let chip = rounded(name.clone(), Kind::Outline, 13.0, true, window, cx)
                    .gap(px(4.0))
                    .py(px(3.0))
                    .px(px(10.0))
                    .child(icon(Icon::Plus, 12.0))
                    .child(label(host.clone()));
                titled(chip, name).on_click(cx.listener(move |this, _, window, cx| {
                    this.add(Some(&host), window, cx);
                }))
            })
            .collect();
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .mt(px(14.0))
            .child(
                div()
                    .flex()
                    .mr(px(2.0))
                    .text_size(px(12.0))
                    .text_color(palette.dim())
                    .child(label("Found in ~/.ssh/config:")),
            )
            .children(hosts);
        Some(row)
    }

    fn list(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let servers = self.servers.read(cx);
        let known = servers.known();
        if !known.is_listed() {
            let is_loading = servers.error().is_none();
            return is_loading.then(|| loading(palette).into_any_element());
        }
        let all = known.all().to_vec();
        if all.is_empty() {
            return Some(none(palette).into_any_element());
        }
        let mut cards = Vec::with_capacity(all.len());
        for (nth, server) in all.iter().enumerate() {
            let id = ElementId::Name(server.id.clone().into());
            let card = window.with_id(id.clone(), |window| self.card(server, window, cx));
            let card = div().id(id).child(card).when(nth > 0, |card| {
                card.border_t_1().border_color(line(palette))
            });
            cards.push(card);
        }
        let list = div()
            .rounded(px(10.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .children(cards);
        Some(list.into_any_element())
    }
}

fn loading(palette: Palette) -> Div {
    div()
        .flex()
        .justify_center()
        .py(px(32.0))
        .text_size(px(13.0))
        .text_color(palette.dim())
        .child(label("Loading servers…"))
}

/// What shows in place of the list while there are none.
fn none(palette: Palette) -> Div {
    const ABOUT: &str = "Add one over SSH to run agents on it, or to let agents here work on it.";
    div()
        .flex()
        .flex_col()
        .items_center()
        .py(px(36.0))
        .px(px(20.0))
        .rounded(px(10.0))
        .border_1()
        .border_dashed()
        .border_color(strong_line(palette))
        .text_size(px(13.0))
        .line_height(relative(1.6))
        .text_center()
        .text_color(palette.dim())
        .child(
            div()
                .flex()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.med())
                .child(label("No servers yet.")),
        )
        .child(div().max_w_full().child(paragraph(ABOUT)))
}

impl Render for Remote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let error = self.servers.read(cx).error();
        let error = error.map(|why| {
            error_box(format!("Couldn't load your servers: {why}"), 12.0, palette).mb(px(12.0))
        });
        div()
            .child(self.head(palette, window, cx))
            .children(error)
            .children(self.list(palette, window, cx))
            .children(self.found(palette, window, cx))
    }
}
