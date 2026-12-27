//! The question before a plugin is taken away (`install/UninstallDialog.tsx`).

use fleetify_client::protocol::PluginInstall;
use fleetify_viewmodel::plugins;
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    SharedString, Window,
};

use super::kit::{
    buttons, cross, dialog, only_choice, title, wrong, Agree, Begun, Dialog, Frame, Parts,
};
use crate::settings::parts::{line, small_text};
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::follow::Follower;

pub struct UninstallDialog {
    state: Entity<AppState>,
    focus: FocusHandle,
    follower: Follower,
    id: String,
    name: String,
    is_busy: bool,
    error: Option<SharedString>,
}

impl UninstallDialog {
    pub fn new(state: Entity<AppState>, install: &PluginInstall, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus: cx.focus_handle(),
            follower: Follower::default(),
            id: install.id.clone(),
            name: plugins::title(&install.manifest).to_owned(),
            is_busy: false,
            error: None,
        }
    }
}

impl EventEmitter<DismissEvent> for UninstallDialog {}

impl Focusable for UninstallDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for UninstallDialog {
    fn is_busy(&self, _: &App) -> bool {
        self.is_busy
    }

    fn follower(&mut self) -> &mut Follower {
        &mut self.follower
    }

    fn settle(&mut self, why: Option<SharedString>) {
        self.is_busy = false;
        self.error = why;
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        self.is_busy = true;
        self.error = None;
        let id = self.id.clone();
        let store = self.state.read(cx).plugins.clone();
        let begun = Begun {
            fails: format!("Couldn't uninstall {}", self.name),
            overlays: self.state.read(cx).overlays.clone(),
            call: store.update(cx, |store, cx| store.uninstall(&id, cx)),
        };
        begun.wait(|()| None, window, cx, |_, (), cx| cx.emit(DismissEvent));
        cx.notify();
    }
}

impl Render for UninstallDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const FRAME: Frame = Frame {
            width: 460.0,
            gap: 18.0,
            comes_in: true,
        };
        const ABOUT: &str =
            "Choose what to remove. Other scopes stay active unless you pick \"Everywhere\".";
        const TAKES: &str = "Removes the plugin completely — files, hook entries, every scope.";
        let palette = palette(window, cx);
        let name = format!("Uninstall {}", self.name);
        let about = small_text(ABOUT, palette.dim())
            .mt(px(4.0))
            .text_size(px(11.0));
        let choice = only_choice(
            "Everywhere",
            "Full uninstall — every scope, every file",
            line(palette),
            palette,
        );
        let agree = Agree {
            says: if self.is_busy {
                "Removing…"
            } else {
                "Remove"
            },
            can: !self.is_busy,
            is_dangerous: true,
        };
        let mut parts = Parts::default();
        parts.extend([
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(div().min_w_0().child(title(name, palette)).child(about))
                .child(cross(palette, window, cx))
                .into_any_element(),
            choice.into_any_element(),
            wrong(TAKES, 11.5).into_any_element(),
        ]);
        let error = self.error.clone().map(|why| wrong(why, 12.0));
        parts.extend(error.map(IntoElement::into_any_element));
        parts.extend([buttons(&agree, palette, window, cx).into_any_element()]);
        let focus = self.focus.clone();
        dialog(self, &FRAME, &focus, parts, window, cx)
    }
}
