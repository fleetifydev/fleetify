//! Settings → Routers (`routers-section.tsx`): whether tasks are routed, what
//! picks the model and what carries the calls, and the services for it.

mod kit;
mod role;
mod service;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use fleetify_desktop::routers::set_master_toggle;
use fleetify_viewmodel::settings::routers::Role;
use gpui::{div, prelude::*, px, relative, Context, Div, Entity, FontWeight, Window};

use self::kit::card;
use self::role::RoleSwitch;
use self::service::ServiceCard;
use super::parts::{bright_switch, line, small_text};
use super::providers::kit::words;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::text::label;

pub struct RoutersPage {
    state: Entity<AppState>,
    roles: [Entity<RoleSwitch>; 2],
    /// By the service's ID.
    cards: HashMap<String, Entity<ServiceCard>>,
    /// What smart routing was turned to, until that is saved.
    turned: Rc<Cell<Option<bool>>>,
}

impl RoutersPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        state.update(cx, AppState::read_routers).detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        let mut page = Self {
            roles: Role::ALL.map(|role| cx.new(|cx| RoleSwitch::new(state.clone(), role, cx))),
            state,
            cards: HashMap::new(),
            turned: Rc::default(),
        };
        page.follow(window, cx);
        page
    }

    /// Gives each service its card.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(routers) = self.state.read(cx).routers.clone() else {
            return;
        };
        for service in routers.listed() {
            let id = &service.id;
            if !self.cards.contains_key(id) {
                let state = self.state.clone();
                let card = cx.new(|cx| ServiceCard::new(state, service, window, cx));
                self.cards.insert(id.clone(), card);
            }
        }
    }

    /// Turns smart routing on or off. One turn is saved after the other, so the
    /// last one stays.
    fn turn(&self, on: bool, cx: &mut Context<Self>) {
        cx.notify();
        if self.turned.replace(Some(on)).is_some() {
            return;
        }
        let state = self.state.read(cx);
        let (services, runtime) = (state.services.clone(), state.runtime.clone());
        let (state, turned) = (self.state.clone(), self.turned.clone());
        cx.spawn(async move |this, cx| {
            while let Some(on) = turned.get() {
                let services = services.clone();
                let done = runtime.spawn(async move { set_master_toggle(&*services, on).await });
                let _ = done.await;
                state.update(cx, AppState::read_routers).await;
                if turned.get() == Some(on) {
                    turned.set(None);
                }
            }
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn master(
        &self,
        is_on: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let about = if is_on {
            "Your router picks the agent and model for Fleet's tasks."
        } else {
            "Off: each session runs on the agent you pick. You can still set routers up below."
        };
        let name = "Smart routing";
        let this = cx.weak_entity();
        let switch = bright_switch(name, is_on, window, cx, move |_, cx| {
            let _ = this.update(cx, |this, cx| this.turn(!is_on, cx));
        });
        card(palette)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(14.0))
            .px(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        words(name, 13.0, palette.high())
                            .line_height(relative(1.3))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(small_text(about, palette.low()).mt(px(3.0))),
            )
            .child(switch)
    }
}

impl Render for RoutersPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let Some(routers) = self.state.read(cx).routers.clone() else {
            return words("Loading routers…", 12.5, palette.dim()).p(px(4.0));
        };
        let [decides, carries] = self.roles.clone();
        let roles = card(palette)
            .flex()
            .flex_col()
            .gap(px(14.0))
            .py(px(14.0))
            .px(px(16.0))
            .child(decides)
            .child(div().h(px(1.0)).bg(line(palette)))
            .child(carries);
        let cards: Vec<_> = routers
            .listed()
            .filter_map(|service| self.cards.get(&service.id).cloned())
            .collect();
        let last = cards.len().saturating_sub(1);
        for (nth, card) in cards.iter().enumerate() {
            card.update(cx, |card, _| card.set_place(nth == 0, nth == last));
        }
        let is_on = self.turned.get().unwrap_or(routers.enabled);
        let services = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(palette.low())
                    .child(label("SERVICES").spacing(0.6 / 11.0)),
            )
            .child(card(palette).children(cards));
        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(self.master(is_on, palette, window, cx))
            .child(roles)
            .child(services)
    }
}
