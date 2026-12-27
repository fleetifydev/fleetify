//! The question about the dashboard sync, for who went through the first set-up
//! before that asked it (`onboarding/dashboard-sync-notice.tsx`). Until it is
//! answered nothing is sent.

use fleetify_desktop::config::saved_cloud_choice;
use fleetify_host::telemetry::choose_cloud_sync;
use fleetify_viewmodel::first_setup::words::SyncQuestion;
use gpui::{
    div, prelude::*, px, relative, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Role, Window,
};

use super::setup::{consent, paragraphs};
use crate::state::AppState;
use crate::theme::{cast, hsla, palette};
use crate::ui::text::label;

const WIDTH: f32 = 460.0;
const PADDING: f32 = 18.0;
/// The least room between the panel and the window's edges.
const AROUND: f32 = 20.0;

/// Asks if there is no answer yet.
pub fn ask(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let (overlays, is_due) = {
        let state = state.read(cx);
        let is_answered = state.launch.read(cx).is_sync_answered;
        let dir = state.services.data_dir().filter(|_| !is_answered);
        let is_due = dir.is_some_and(|dir| saved_cloud_choice(&dir).is_none());
        (state.overlays.clone(), is_due)
    };
    if !is_due {
        return;
    }
    let notice = cx.new(|cx| Notice {
        state: state.clone(),
        question: SyncQuestion::new(None),
        is_answered: false,
        focus: cx.focus_handle(),
    });
    overlays.update(cx, |overlays, cx| overlays.insist(&notice, window, cx));
}

struct Notice {
    state: Entity<AppState>,
    question: SyncQuestion,
    is_answered: bool,
    /// The notice's own: neither answer is picked for the user.
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for Notice {}

impl Focusable for Notice {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Notice {
    fn answer(&mut self, is_on: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_answered, true) {
            return;
        }
        let (launch, services, runtime) = {
            let state = self.state.read(cx);
            let services = state.services.clone();
            (state.launch.clone(), services, state.runtime.clone())
        };
        launch.update(cx, |launch, _| launch.is_sync_answered = true);
        let saved = runtime.spawn(async move {
            let dir = services.data_dir().unwrap_or_default();
            // What went wrong is in the log. The next launch asks again then.
            let _ = choose_cloud_sync(&dir, is_on).await;
        });
        cx.spawn(async move |this, cx| {
            let _ = saved.await;
            let _ = this.update(cx, |_, cx| cx.emit(DismissEvent));
        })
        .detach();
        cx.notify();
    }
}

impl Render for Notice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let colors = &palette.theme.color;
        let room = f32::from(window.viewport_size().width) - 2.0 * AROUND;
        let width = room.min(WIDTH);
        let title = div()
            .text_size(px(14.0))
            .line_height(relative(1.3))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label("Dashboard sync").spacing(-0.005));
        let text = div()
            .mt(px(8.0))
            .text_size(px(13.0))
            .line_height(relative(1.55))
            .text_color(hsla(colors.text.primary))
            .children(paragraphs(
                &self.question.text,
                width - 2.0 * (PADDING + 1.0),
                cx,
            ));
        let this = cx.entity();
        let answer = move |is_on: bool, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.answer(is_on, cx));
        };
        let choices = &self.question.choices;
        let answers = consent(choices, self.is_answered, palette, window, cx, answer);
        let shade = |alpha: f32| gpui::black().opacity(alpha);
        let panel = div()
            .id("dashboard sync")
            .role(Role::Dialog)
            .aria_label("Dashboard sync")
            .track_focus(&self.focus)
            .w(px(width))
            .p(px(PADDING))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(colors.border.sidebar))
            .bg(hsla(colors.surface.sidebar))
            .shadow(vec![
                cast(shade(0.45), [0.0, 20.0], 50.0, 0.0),
                cast(shade(0.25), [0.0, 4.0], 12.0, 0.0),
            ])
            .child(title)
            .child(text)
            .child(answers);
        div()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(shade(0.55))
            .child(panel)
    }
}
