//! The skeleton's one view: the titles of the sessions, live.

use fleetify_host::backend_ready::BackendStart;
use fleetify_tokens::{typography, Theme};
use fleetify_viewmodel::observe::Shown;
use fleetify_viewmodel::sessions::list::{Entry, Row, RowState};
use fleetify_viewmodel::sessions::{SessionList, SessionListVm};
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, SharedString, Subscription, Task, Window,
};
use tokio::sync::watch;

use crate::theme::{for_appearance, rgba};

/// Shows the session list by its changes, as every screen will
/// (docs/native/adr/0004-state-and-threads.md).
pub struct SessionTitles {
    shown: Shown<SessionList>,
    start: BackendStart,
    _updates: Task<()>,
    _start: Task<()>,
    _appearance: Subscription,
}

impl SessionTitles {
    /// Follows `sessions` and the backend's start until the view is gone.
    pub fn new(
        sessions: SessionListVm,
        mut started: watch::Receiver<BackendStart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start = started.borrow_and_update().clone();
        // Both tasks run on the window's thread and only wait there: what they
        // wait for is made on the core's.
        let updates = cx.spawn(async move |this, cx| loop {
            let mut changes = sessions.list().subscribe();
            loop {
                let Some(update) = changes.next().await else {
                    return;
                };
                let shown = this.update(cx, |this, cx| {
                    cx.notify();
                    this.shown.update(update)
                });
                match shown {
                    Ok(Ok(())) => {}
                    // An update was missed: a new subscription starts from the
                    // whole list.
                    Ok(Err(_)) => break,
                    Err(_) => return,
                }
            }
        });
        let start_task = cx.spawn(async move |this, cx| {
            while started.changed().await.is_ok() {
                let start = started.borrow_and_update().clone();
                let told = this.update(cx, |this, cx| {
                    this.start = start;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        Self {
            shown: Shown::default(),
            start,
            _updates: updates,
            _start: start_task,
            _appearance: cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        }
    }

    /// What to say in place of the list, or above it.
    fn notice(&self) -> Option<SharedString> {
        let list = &self.shown.snapshot;
        if let BackendStart::Failed(why) = &self.start {
            return Some(format!("The backend didn't start: {why:?}").into());
        }
        if !list.loaded {
            return Some("Starting…".into());
        }
        if let Some(trouble) = &list.trouble {
            return Some(format!("The list may be old: {trouble}").into());
        }
        list.entries.is_empty().then(|| "No sessions yet".into())
    }
}

impl Render for SessionTitles {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = for_appearance(window.appearance());
        let rows = self
            .shown
            .snapshot
            .entries
            .iter()
            .filter_map(|entry| match &**entry {
                Entry::Session(row) => Some(session(row, theme)),
                _ => None,
            });
        div()
            .id("sessions")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .bg(rgba(theme.color.surface.page))
            .text_color(rgba(theme.color.text.primary))
            .text_size(px(typography::body::SIZE))
            .line_height(relative(typography::body::LEADING))
            .children(
                self.notice()
                    .map(|notice| div().text_color(rgba(theme.color.text.dim)).child(notice)),
            )
            .children(rows)
    }
}

/// One session: its title, what it is doing, and how long ago it was used.
fn session(row: &Row, theme: &Theme) -> AnyElement {
    let (state, color) = match row.state {
        RowState::Waiting => ("waiting", theme.color.status.waiting),
        RowState::Running => ("running", theme.color.status.running),
        RowState::Error => ("failed", theme.color.status.failed),
        RowState::Starting => ("starting", theme.color.text.dim),
        RowState::Idle => ("idle", theme.color.text.dim),
    };
    div()
        .flex()
        .gap_3()
        .child(SharedString::from(row.title.clone()))
        .child(div().text_color(rgba(color)).child(state))
        .child(
            div()
                .text_color(rgba(theme.color.text.dim))
                .child(SharedString::from(row.ago.clone())),
        )
        .into_any_element()
}
