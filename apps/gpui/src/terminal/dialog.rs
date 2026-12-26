//! A terminal on a server, over the window
//! (`remote/remote-terminal-dialog.tsx`). Only Close closes it, which ends the
//! terminal.

use fleetify_host::terminal::{Job, Purpose};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, SharedString, Window,
};
use tokio::runtime::Handle;

use super::TerminalView;
use crate::assets::Icon;
use crate::settings::parts::line;
use crate::settings::remote::kit::{pressed_by, Kind};
use crate::state::AppState;
use crate::theme::{cast, hsla, palette};
use crate::ui::dialog::{coming_in, scrim};
use crate::ui::icon::icon;
use crate::ui::text::label;

/// The program ended, with this code if it said one.
pub struct Ended(pub Option<i64>);

/// Opens a terminal for `job` on the server with this ID and name.
pub fn open(
    state: &Entity<AppState>,
    server: (String, String),
    job: Job,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ServerTerminal> {
    let state = state.read(cx);
    let (overlays, runtime) = (state.overlays.clone(), state.runtime.clone());
    let terminal = cx.new(|cx| ServerTerminal::new(server, job, runtime, window, cx));
    // It stays: Escape is the terminal's.
    overlays.update(cx, |overlays, cx| overlays.insist(&terminal, window, cx));
    terminal
}

pub struct ServerTerminal {
    title: SharedString,
    terminal: Entity<TerminalView>,
}

impl EventEmitter<DismissEvent> for ServerTerminal {}
impl EventEmitter<Ended> for ServerTerminal {}

impl Focusable for ServerTerminal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.terminal.focus_handle(cx)
    }
}

impl ServerTerminal {
    /// For `job` on the server `id`, which the user calls `name`.
    fn new(
        (id, name): (String, String),
        job: Job,
        runtime: Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = job.title(&name).into();
        let purpose = Purpose::Server { id, name, job };
        let terminal = cx.new(|cx| TerminalView::new(purpose, runtime, window, cx));
        cx.subscribe(&terminal, |_, _, Ended(code), cx| cx.emit(Ended(*code)))
            .detach();
        Self { title, terminal }
    }
}

impl Render for ServerTerminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let room = window.viewport_size();
        let cross = pressed_by("Close", Kind::Plain, true, window, cx)
            .p(px(6.0))
            .child(icon(Icon::X, 15.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let close = pressed_by("Close the terminal", Kind::Outline, true, window, cx)
            .aria_label("Close")
            .py(px(5.0))
            .px(px(14.0))
            .child(label("Close"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let head = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .pt(px(14.0))
            .px(px(16.0))
            .pb(px(10.0))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.high())
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .mt(px(3.0))
                            .text_size(px(12.0))
                            .text_color(palette.dim())
                            .child(label("Close this window when you're done.")),
                    ),
            )
            .child(cross);
        let panel = div()
            .id("server-terminal")
            .role(gpui::Role::Dialog)
            .aria_label(self.title.clone())
            .occlude()
            .flex()
            .flex_col()
            .w((room.width * 0.92).min(px(860.0)))
            .h((room.height * 0.84).min(px(560.0)))
            .overflow_hidden()
            .rounded(px(12.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .shadow(vec![cast(
                gpui::black().opacity(0.4),
                [0.0, 20.0],
                60.0,
                0.0,
            )])
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(px(16.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(line(palette))
                    .overflow_hidden()
                    .child(self.terminal.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .pt(px(10.0))
                    .px(px(16.0))
                    .pb(px(14.0))
                    .child(close),
            );
        coming_in(scrim(panel).p_0().bg(gpui::black().opacity(0.5)))
    }
}
