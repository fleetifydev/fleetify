//! Says at the window's corner that an agent waits for the user's word where no
//! chat shows it (`waiting-notice.tsx`).

use fleetify_viewmodel::sessions::waiting::{Waiting, WaitingLook, WaitingRow};
use gpui::{div, prelude::*, px, Context, Div, Entity, FontWeight, Role, SharedString, Window};

use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

pub struct WaitingNotice {
    state: Entity<AppState>,
    waiting: Waiting,
    now: WaitingLook,
}

impl WaitingNotice {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| this.look(window, cx))
            .detach();
        cx.observe_window_activation(window, |this, window, cx| this.look(window, cx))
            .detach();
        Self {
            state,
            waiting: Waiting::default(),
            now: WaitingLook::default(),
        }
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        if !state.list().loaded {
            return;
        }
        let sessions: Vec<_> = state.sessions().cloned().collect();
        // What lies over the chats hides them.
        let open = if state.is_covered() {
            Vec::new()
        } else {
            state.shown_sessions()
        };
        let chats = state.chats();
        let is_here = window.is_window_active();
        let next = self
            .waiting
            .look(&sessions, &open, is_here, |id| chats.asks_about(id));
        if next.calls {
            window.request_attention();
        }
        if next != self.now {
            self.now = next;
            cx.notify();
        }
    }

    fn row(&self, row: &WaitingRow, palette: Palette, cx: &mut Context<Self>) -> Div {
        let button = |id: &str, name: &'static str| {
            pressable(
                SharedString::from(format!("{id} {}", row.session)),
                name.to_owned(),
            )
            .flex_none()
            .justify_center()
            .h(px(26.0))
            .rounded(px(7.0))
        };
        let (opened, dismissed) = (row.session.clone(), row.session.clone());
        let open = button("open", "Open")
            .px(px(10.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.sidebar))
            .bg(hsla(palette.theme.color.surface.active))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label("Open"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.update(cx, |state, cx| {
                    state.uncover_all(cx);
                    state.open_chat(&opened, cx);
                });
            }));
        let dismiss = button("dismiss", "Dismiss")
            .w(px(26.0))
            .text_color(palette.med())
            .hover(|dismiss| dismiss.bg(palette.fg(0.06)).text_color(palette.high()))
            .child(icon(Icon::X, 13.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.waiting.dismiss(&dismissed);
                this.look(window, cx);
            }));
        card(palette)
            .p(px(6.0))
            .pl(px(12.0))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.med())
                    .child(icon(Icon::Hourglass, 14.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(palette.high())
                    .child(label(row.says.clone()).cut()),
            )
            .child(open)
            .child(titled(dismiss, "Dismiss"))
    }
}

fn card(palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .w_full()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.subtle))
        .bg(hsla(palette.theme.color.surface.sidebar))
        .shadow(vec![cast(
            gpui::black().opacity(0.25),
            [0.0, 4.0],
            12.0,
            0.0,
        )])
        .occlude()
}

impl Render for WaitingNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let rows = self.now.rows.clone();
        let rows: Vec<_> = rows.iter().map(|row| self.row(row, palette, cx)).collect();
        let more = self.now.more.clone().map(|more| {
            card(palette)
                .py(px(6.0))
                .px(px(12.0))
                .text_size(px(12.0))
                .text_color(palette.med())
                .child(label(more))
        });
        div()
            .id("waiting")
            .role(Role::Status)
            .absolute()
            .right(px(16.0))
            .bottom(px(16.0))
            .w(px(380.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(rows)
            .children(more)
    }
}
