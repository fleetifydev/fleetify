//! What picks the model, or what carries the calls (`routers/role-switch.tsx`):
//! a click puts one of those that are connected to use.

use fleetify_viewmodel::settings::routers::{Role, Routers};
use gpui::{div, prelude::*, px, relative, Context, Entity, FontWeight, SharedString, Window};

use super::kit::{choices, mark, wrong, Choice, Looks};
use crate::settings::providers::kit::words;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::text::paragraph;

const LOOKS: Looks = Looks {
    radii: [9.0, 6.0],
    x: 11.0,
    size: 12.5,
    spacing: 0.0,
};

/// What is beside a role's name in a window that isn't narrow.
const ROOM: f32 = 568.0;

pub struct RoleSwitch {
    state: Entity<AppState>,
    role: Role,
    is_busy: bool,
    error: Option<SharedString>,
}

impl RoleSwitch {
    pub fn new(state: Entity<AppState>, role: Role, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            role,
            is_busy: false,
            error: None,
        }
    }

    fn pick(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.error = None;
        cx.notify();
        let state = self.state.read(cx);
        let (routing, role, id) = (state.routing.clone(), self.role, id.to_owned());
        let done = state
            .runtime
            .spawn(async move { routing.put_to_use(role, id).await });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                this.error = done.err().map(Into::into);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RoleSwitch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let routers = self.state.read(cx).routers.clone().unwrap_or_default();
        let all: Vec<_> = Routers::choices(&routers, self.role)
            .map(|service| Choice {
                id: service.id.clone().into(),
                name: service.short_name().to_owned().into(),
                mark: Some(mark(&service.id, service.short_name(), 15.0, palette)),
                is_picked: service.is_used_as(self.role),
                is_enabled: !self.is_busy,
            })
            .collect();
        let is_alone = all.len() == 1;
        let this = cx.weak_entity();
        let name = self.role.name();
        let all = choices(name, LOOKS, all, palette, window, cx, move |id, _, cx| {
            let _ = this.update(cx, |this, cx| this.pick(id, cx));
        });
        let about = div()
            .mt(px(6.0))
            .text_size(px(11.5))
            .line_height(relative(1.45))
            .text_color(palette.dim())
            .child(paragraph(self.role.about(is_alone)).in_room_of(ROOM));
        div()
            .flex()
            .items_start()
            .gap(px(14.0))
            .child(
                words(name, 12.5, palette.high())
                    .flex_none()
                    .w(px(64.0))
                    .pt(px(7.0))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(all)
                    .child(about)
                    .children(self.error.clone().map(|error| wrong(error).mt(px(4.0)))),
            )
    }
}
