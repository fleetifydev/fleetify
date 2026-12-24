//! Settings → Plugins, which leads to the plugins' own page.

use fleetify_viewmodel::navigation::Page;
use gpui::{div, prelude::*, Context, Entity, Window};

use super::parts::{button, card, heading, medium, row, Tones};
use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::icon::icon;
use crate::ui::text::label;

pub struct Plugins {
    state: Entity<AppState>,
}

impl Plugins {
    pub fn new(state: Entity<AppState>) -> Self {
        Self { state }
    }
}

impl Render for Plugins {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let mut lead = |name: &'static str| {
            let state = self.state.clone();
            medium(button(name, Tones::ghost(palette), 7.0, true, window, cx))
                .child(label(name))
                .child(icon(Icon::ArrowUpRight, 11.0))
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.show(Page::Plugins, cx);
                        state.close_settings(cx);
                    });
                })
        };
        let open = lead("Open");
        let manage = lead("Manage");
        div().child(heading("Plugins", palette)).child(
            card(palette)
                .child(
                    row("Browse plugins")
                        .about("Discover agents, tools, and rule packs published by the community.")
                        .control(open),
                )
                .child(
                    row("Installed plugins")
                        .about(
                            "Manage what you've installed. Switch to the Installed tab inside \
                             Plugins.",
                        )
                        .last()
                        .control(manage),
                ),
        )
    }
}
