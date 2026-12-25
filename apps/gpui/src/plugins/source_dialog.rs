//! The form for a new source (`sources/AddSourceDialog.tsx`).

use fleetify_viewmodel::plugins::source_name;
use gpui::{
    div, prelude::*, px, relative, App, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, SharedString, Window,
};
use gpui_base::input::InputState;

use super::kit::{
    buttons, cross, dialog, follow_field, over_part, title, wrong, Agree, Begun, Boxed, Dialog,
    Frame, Parts,
};
use crate::settings::parts::small_text;
use crate::settings::providers::kit::typed;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::field::field;
use crate::ui::follow::Follower;

pub struct SourceDialog {
    state: Entity<AppState>,
    focus: FocusHandle,
    follower: Follower,
    address: Entity<InputState>,
    name: Entity<InputState>,
    is_busy: bool,
    error: Option<SharedString>,
}

impl SourceDialog {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = field("https://github.com/owner/repo", window, cx);
        let name = field("Defaults to the repository's name", window, cx);
        for field in [&address, &name] {
            follow_field(field, Self::agree, window, cx);
        }
        Self {
            state,
            focus: cx.focus_handle(),
            follower: Follower::default(),
            address,
            name,
            is_busy: false,
            error: None,
        }
    }

    fn field(
        &self,
        name: &str,
        is_mono: bool,
        field: &Entity<InputState>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let boxed = Boxed {
            y: 8.0,
            x: 12.0,
            radius: 7.0,
            size: 12.5,
            is_mono,
            is_lit: true,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(over_part(name, 10.0, palette.ghost()))
            .child(boxed.show(field, palette, window, cx))
    }
}

impl EventEmitter<DismissEvent> for SourceDialog {}

impl Focusable for SourceDialog {
    /// The address is typed first.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.address.focus_handle(cx)
    }
}

impl Dialog for SourceDialog {
    fn is_busy(&self, _: &App) -> bool {
        self.is_busy
    }

    fn is_filled(&self, cx: &App) -> bool {
        let fields = [&self.address, &self.name];
        fields.iter().any(|field| !typed(field, cx).is_empty())
    }

    fn follower(&mut self) -> &mut Follower {
        &mut self.follower
    }

    fn settle(&mut self, why: Option<SharedString>) {
        self.is_busy = false;
        self.error = why;
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = typed(&self.address, cx);
        if self.is_busy || address.is_empty() {
            return;
        }
        let name = source_name(&typed(&self.name, cx), &address);
        self.is_busy = true;
        self.error = None;
        let store = self.state.read(cx).plugins.clone();
        let begun = Begun {
            fails: format!("Couldn't add {name}"),
            overlays: self.state.read(cx).overlays.clone(),
            call: store.update(cx, |store, cx| store.add_source(address, name, cx)),
        };
        begun.wait(|()| None, window, cx, |_, (), cx| cx.emit(DismissEvent));
        cx.notify();
    }
}

impl Render for SourceDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const FRAME: Frame = Frame {
            width: 460.0,
            gap: 16.0,
            comes_in: true,
        };
        const ABOUT: &str = "Paste a GitHub repository URL. Fleet auto-detects whether it's a \
                             multi-plugin catalog or a single-plugin repo and adds it to your \
                             sources.";
        let palette = palette(window, cx);
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .child(title("Add a plugin source", palette))
            .child(cross(palette, window, cx));
        let about = small_text(ABOUT, palette.dim()).line_height(relative(1.55));
        let address = self.field("GitHub repo URL", true, &self.address, palette, window, cx);
        let name = self.field(
            "Display name (optional)",
            false,
            &self.name,
            palette,
            window,
            cx,
        );
        let agree = Agree {
            says: if self.is_busy { "Adding…" } else { "Add" },
            can: !self.is_busy && !typed(&self.address, cx).is_empty(),
            is_dangerous: false,
        };
        let mut parts = Parts::default();
        parts.extend([head, about, address, name].map(IntoElement::into_any_element));
        let error = self.error.clone().map(|why| wrong(why, 12.0));
        parts.extend(error.map(IntoElement::into_any_element));
        parts.extend([buttons(&agree, palette, window, cx).into_any_element()]);
        let focus = self.focus.clone();
        dialog(self, &FRAME, &focus, parts, window, cx)
    }
}
