//! Settings → Providers (`providers-section.tsx`): what new sessions start
//! with, the agents, and the providers that are reached with a key.

mod accounts;
mod agent_card;
mod agents;
mod checklist;
mod cloudflare;
mod default_model;
pub(super) mod kit;
mod models;
mod ollama;
mod ollama_models;
mod picker;
mod provider_card;
pub(super) mod select;
mod sign_in;

use std::time::Duration;

use fleetify_host::ui_state::ProvidersTab;
use gpui::{
    div, prelude::*, px, AnyView, Context, Div, Entity, FontWeight, Role, Stateful, Window,
};

use self::agents::Agents;
use self::default_model::DefaultModel;
use self::models::Models;
use super::parts::line;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::motion::Hover;
use crate::ui::text::label;

const FADES: Duration = Duration::from_millis(120);

pub struct Providers {
    state: Entity<AppState>,
    default: Entity<DefaultModel>,
    tab: ProvidersTab,
    shows: AnyView,
}

impl Providers {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tab = state.read(cx).remembered.get().providers_tab;
        let its = state.clone();
        Self {
            default: cx.new(|cx| DefaultModel::new(its, cx)),
            shows: Self::view(&state, tab, window, cx),
            state,
            tab,
        }
    }

    fn view(
        state: &Entity<AppState>,
        tab: ProvidersTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyView {
        let state = state.clone();
        match tab {
            ProvidersTab::Agents => cx.new(|cx| Agents::new(state, window, cx)).into(),
            ProvidersTab::Models => cx.new(|cx| Models::new(state, window, cx)).into(),
        }
    }

    fn show(&mut self, tab: ProvidersTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.shows = Self::view(&self.state, tab, window, cx);
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| kept.providers_tab = tab);
        cx.notify();
    }

    fn tab(
        &self,
        name: &'static str,
        tab: ProvidersTab,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_on = self.tab == tab;
        window.with_id(name, |window| {
            let hover = Hover::of("hover", window, cx);
            let color = if is_on || hover.is_on(cx) {
                palette.high()
            } else {
                palette.low()
            };
            let under = palette.high().opacity(if is_on { 1.0 } else { 0.0 });
            let color = faded("color", color, FADES, window, cx);
            let under = faded("under", under, FADES, window, cx);
            let weight = if is_on {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            };
            ringed(pressable(name, name), name, 2.0, window, cx)
                .role(Role::Tab)
                .aria_selected(is_on)
                .py(px(9.0))
                .px(px(14.0))
                .border_b_2()
                .border_color(under)
                .text_size(px(13.0))
                .font_weight(weight)
                .text_color(color)
                .on_hover(hover.listen())
                .child(label(name))
                .on_click(cx.listener(move |this, _, window, cx| this.show(tab, window, cx)))
        })
    }

    fn tabs(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("tabs")
            .role(Role::TabList)
            .relative()
            .flex()
            .gap(px(4.0))
            .mb(px(18.0))
            // Under the marks of the tabs, not below them.
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(line(palette)),
            )
            .child(self.tab("Providers", ProvidersTab::Agents, palette, window, cx))
            .child(self.tab("API", ProvidersTab::Models, palette, window, cx))
    }
}

impl Render for Providers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        div()
            .child(self.default.clone())
            .child(self.tabs(palette, window, cx))
            .child(self.shows.clone())
    }
}
