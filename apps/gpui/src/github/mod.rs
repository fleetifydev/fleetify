//! Where the user signs in to GitHub, for Fleetify and the agents
//! (`integrations/github-connect-dialog.tsx`).

mod pictures;
mod tile;

use fleetify_host::github::GitHubSetup;
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Role, Task, Window,
};

use self::pictures::Pictures;
use crate::assets::Icon;
use crate::plugins::kit::{button, ground, words, Skin};
use crate::settings::parts::{line, small_text};
use crate::settings::providers::kit::redrawn_by;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, palette, Palette};
use crate::ui::dialog::scrim;
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// Opens the dialog over the window. `closed` is done once it closes, whether
/// or not the user signed in.
pub fn open(
    state: &Entity<AppState>,
    closed: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (setup, overlays, runtime) = {
        let state = state.read(cx);
        (
            state.github.clone(),
            state.overlays.clone(),
            state.runtime.clone(),
        )
    };
    setup.look();
    let dialog = cx.new(|cx| {
        cx.on_release(|this: &mut GitHubDialog, cx| this.pictures.forget(cx))
            .detach();
        GitHubDialog {
            focus: cx.focus_handle(),
            scroll: SmoothScroll::default(),
            pictures: Pictures::new(runtime),
            _follows: redrawn_by(setup.shown(), cx),
            setup,
        }
    });
    cx.subscribe(&dialog, move |_, _: &DismissEvent, cx| closed(cx))
        .detach();
    overlays.update(cx, |overlays, cx| overlays.open_dialog(&dialog, window, cx));
}

/// Does `then` each time the sign-in has changed and the backend knows of it,
/// for as long as the task is kept.
pub fn when_changed<V: 'static>(
    setup: &GitHubSetup,
    cx: &mut Context<V>,
    then: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> Task<()> {
    let mut shown = setup.shown();
    let mut told = shown.borrow_and_update().told;
    cx.spawn(async move |this, cx| {
        while shown.changed().await.is_ok() {
            let now = shown.borrow_and_update().told;
            if std::mem::replace(&mut told, now) == now {
                continue;
            }
            if this.update(cx, |this, cx| then(this, cx)).is_err() {
                return;
            }
        }
    })
}

struct GitHubDialog {
    setup: GitHubSetup,
    focus: FocusHandle,
    scroll: SmoothScroll,
    pictures: Pictures,
    _follows: Task<()>,
}

impl EventEmitter<DismissEvent> for GitHubDialog {}

impl Focusable for GitHubDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GitHubDialog {
    /// A part of the dialog, which comes in sight when the keyboard goes there.
    fn around(
        &self,
        name: impl Into<ElementId>,
        part: impl IntoElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = window.use_keyed_state(name, cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone();
        div()
            .relative()
            .track_focus(&focus)
            .child(part)
            .children(self.scroll.follow(&focus, None, window, cx))
    }

    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let skin = Skin::still(palette.low(), None, None, 6.0);
        let close = button("Close", skin, true, window, cx)
            .size(px(26.0))
            .child(icon(Icon::X, 14.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        div()
            .flex()
            .items_center()
            .mb(px(12.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("GitHub")),
            )
            .child(close)
    }
}

impl Render for GitHubDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const WIDTH: f32 = 520.0;
        const PADDING: f32 = 20.0;
        const ABOUT: &str = "Fleetify and your agents use this GitHub sign-in: pull requests, \
                             private repositories, and the GitHub plugin's tools.";
        let palette = palette(window, cx);
        let head = self.head(palette, window, cx);
        let head = self.around("head", head, window, cx);
        let tile = self.tile(palette, window, cx);
        let skin = Skin::solid(7.0, palette);
        let done = button("Done", skin, true, window, cx)
            .py(px(6.0))
            .px(px(16.0));
        let done = words(done, "Done", 12.5, FontWeight::SEMIBOLD)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let done = div().flex().justify_end().mt(px(14.0)).child(done);
        let done = self.around("done", done, window, cx);
        let most = window.viewport_size().height * 0.85 - px(2.0);
        let area = self.scroll.area("parts", window, cx).max_h(most).child(
            div()
                .p(px(PADDING))
                .child(head)
                .child(small_text(ABOUT, palette.low()).mb(px(4.0)))
                .child(tile)
                .child(done),
        );
        let shadow = cast(gpui::black().opacity(0.4), [0.0, 20.0], 60.0, 0.0);
        let panel = div()
            .id("panel")
            .role(Role::Dialog)
            .aria_label("Connect GitHub")
            .occlude()
            .w_full()
            .max_w(px(WIDTH))
            .rounded(px(12.0))
            .border_1()
            .border_color(line(palette))
            .bg(ground(palette))
            .shadow(vec![shadow])
            // A press on the panel isn't one on what is around it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.scroll.with_thumb("github", area, palette));
        scrim(panel)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
    }
}
