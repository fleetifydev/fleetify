//! The card beside a session's row while the pointer rests on it
//! (`layout/session-preview-card.tsx`, `session-hover-preview.tsx`).

use std::path::PathBuf;
use std::time::Duration;

use fleetify_desktop::git;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::text::offered_name;
use fleetify_viewmodel::sessions::list::{folder_tail, Entry, Row, RowState};
use fleetify_viewmodel::sessions::used::Used;
use gpui::{
    anchored, div, point, prelude::*, px, Anchor, Animation, AnimationExt as _, AnyElement, Bounds,
    Context, Entity, FontWeight, Pixels, SharedString, Task, WeakEntity, Window,
};

use super::Sidebar;
use crate::assets::mono;
use crate::state::AppState;
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::logo::logo;
use crate::ui::mark::spinner;
use crate::ui::menu::float_shadows;
use crate::ui::text::label;

/// How long the pointer rests before the card opens, and is away before it
/// closes.
const OPENS: Duration = Duration::from_millis(400);
const CLOSES: Duration = Duration::from_millis(200);
/// How often git is asked while the card shows.
const ASKS: Duration = Duration::from_millis(500);
const COMES: Duration = Duration::from_millis(140);
const WIDTH: f32 = 280.0;

impl Sidebar {
    pub(super) fn hover_row(
        &mut self,
        id: &str,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !on {
            if self.hovered.as_deref() == Some(id) {
                self.hovered = None;
                self.card_opens = Task::ready(());
                self.close_card_soon(cx);
                cx.notify();
            }
            return;
        }
        self.hovered = Some(id.to_owned());
        cx.notify();
        if self.carded.as_deref() == Some(id) {
            self.card_closes = Task::ready(());
            return;
        }
        let id = id.to_owned();
        self.card_opens = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(OPENS).await;
            let _ = this.update_in(cx, |this, _, cx| this.open_card(id, cx));
        });
    }

    /// Forgets the row that the pointer is on. The sidebar leaves the window,
    /// and no row says any more that the pointer left it.
    pub(super) fn leave_row(&mut self, cx: &mut Context<Self>) {
        if self.hovered.take().is_some() || self.carded.is_some() {
            self.close_card(cx);
        }
    }

    fn open_card(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(beside) = self.rows.borrow().get(&id).copied() else {
            return;
        };
        if self.dragged.is_some() || self.state.read(cx).overlays.read(cx).is_busy() {
            return;
        }
        self.card_closes = Task::ready(());
        self.carded = Some(id.clone());
        let sidebar = cx.entity().downgrade();
        let state = self.state.clone();
        let card = cx.new(|cx| Card::new(state, sidebar, id, beside, cx));
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| {
            overlays.set_card(Some(card.into()), cx);
        });
    }

    fn close_card_soon(&mut self, cx: &mut Context<Self>) {
        self.card_closes = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CLOSES).await;
            let _ = this.update(cx, |this, cx| this.close_card(cx));
        });
    }

    /// Closes the card once its session is gone. The row that would say that
    /// the pointer left is gone too.
    pub(super) fn drop_stale_card(&mut self, cx: &mut Context<Self>) {
        let of = self.carded.as_deref();
        if of.is_some_and(|id| self.state.read(cx).session(id).is_none()) {
            self.close_card(cx);
        }
    }

    pub(super) fn close_card(&mut self, cx: &mut Context<Self>) {
        self.card_opens = Task::ready(());
        self.carded = None;
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.set_card(None, cx));
    }
}

/// What git says of the session's folder.
#[derive(Default, PartialEq)]
struct Changes {
    branch: Option<String>,
    plus: i64,
    minus: i64,
}

struct Card {
    state: Entity<AppState>,
    sidebar: WeakEntity<Sidebar>,
    id: String,
    beside: Bounds<Pixels>,
    changes: Changes,
    _asking: Task<()>,
}

impl Card {
    fn new(
        state: Entity<AppState>,
        sidebar: WeakEntity<Sidebar>,
        id: String,
        beside: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let (folder, runtime) = {
            let state = state.read(cx);
            let folder = state.session(&id).map(|session| {
                PathBuf::from(
                    session
                        .worktree_path
                        .as_ref()
                        .unwrap_or(&session.project_path),
                )
            });
            (folder, state.runtime.clone())
        };
        let folder = folder.filter(|folder| !folder.as_os_str().is_empty());
        let asking = cx.spawn(async move |this, cx| {
            let Some(folder) = folder else { return };
            loop {
                let asked = folder.clone();
                let answer = runtime.spawn(async move { git::working_diff(&asked).await });
                let Ok(answer) = answer.await else { return };
                let told = this.update(cx, |this, cx| {
                    let changes = Changes {
                        branch: answer["branch"].as_str().map(str::to_owned),
                        plus: answer["plus"].as_i64().unwrap_or(0),
                        minus: answer["minus"].as_i64().unwrap_or(0),
                    };
                    if this.changes != changes {
                        this.changes = changes;
                        cx.notify();
                    }
                });
                if told.is_err() {
                    return;
                }
                cx.background_executor().timer(ASKS).await;
            }
        });
        Self {
            state,
            sidebar,
            id,
            beside,
            changes: Changes::default(),
            _asking: asking,
        }
    }

    fn head(&self, row: &Row, title: String, palette: Palette) -> impl IntoElement {
        let (word, color) = match row.state {
            RowState::Waiting => ("Your turn", palette.high()),
            RowState::Running | RowState::Starting => ("Working", palette.med()),
            RowState::Error => ("Failed", palette.med()),
            RowState::Idle => ("Idle", palette.med()),
        };
        let works = word == "Working";
        div()
            .flex()
            .gap(px(10.0))
            .child(div().flex_none().mt(px(1.0)).child(logo(&row.tool, 16.0)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.high())
                            .child(label(title).cut()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(palette.dim())
                            .when(works, |state| {
                                state.child(spinner(10.0, 1.8, palette.med()))
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color)
                                    .child(label(word)),
                            )
                            .children(row.detail().map(|detail| label(detail.to_owned()).cut())),
                    ),
            )
    }
}

/// How much each of the last replies took, and all of them.
fn chart(used: &Used, palette: Palette) -> impl IntoElement {
    const WIDE: f32 = 252.0;
    const HIGH: f32 = 34.0;
    const GAP: f32 = 3.0;
    let count = used.bars.len();
    let wide = ((WIDE - GAP * (count - 1) as f32) / count as f32).min(18.0);
    let bars = used.bars.iter().enumerate().map(|(nth, part)| {
        let strong = if nth + 1 == count { 0.6 } else { 0.22 };
        div()
            .flex_none()
            .w(px(wide))
            .h(px((part * (HIGH - 2.0)).max(2.0)))
            .rounded(px((wide / 2.0).min(2.5)))
            .bg(palette.fg(strong))
    });
    let says = match &used.amount {
        Some(amount) => format!("{} · {amount}", used.replies),
        None => used.replies.clone(),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().h(palette.hairline()).mb(px(4.0)).bg(palette.fg(0.12)))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(GAP))
                .h(px(HIGH))
                .children(bars),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(8.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.high())
                        .child(label(used.tokens.clone()).tabular()),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .text_color(palette.dim())
                        .child(label(says).cut()),
                ),
        )
}

/// A line of the card's table.
fn line(name: &'static str, value: impl IntoElement, palette: Palette) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap(px(8.0))
        .min_w_0()
        .text_size(px(12.0))
        .child(
            div()
                .flex_none()
                .w(px(62.0))
                .text_color(palette.ghost())
                .child(label(name)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .text_color(palette.med())
                .child(value),
        )
        .into_any_element()
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let state = self.state.read(cx);
        let row = state
            .list()
            .entries
            .iter()
            .find_map(|entry| match &**entry {
                Entry::Session(row) if row.id == self.id => Some(row.clone()),
                _ => None,
            });
        let (Some(session), Some(row)) = (state.session(&self.id).cloned(), row) else {
            return div().into_any_element();
        };
        let mono = mono(cx);
        let code = |text: String| {
            div()
                .flex()
                .min_w_0()
                .font_family(mono.clone())
                .text_size(px(11.5))
                .child(label(text).cut())
        };
        let folder = folder_tail(&session.project_path);
        let branch = self.changes.branch.clone().or(session.worktree_branch);
        let model = session.model_name.filter(|model| !model.is_empty());
        let model = model.map(|model| offered_name(&model));
        let used = state.used(&self.id, true).unwrap_or_default();
        let use_line = used.line.clone().filter(|_| used.bars.is_empty());
        let use_line = use_line.map(|used| line("Usage", label(used).cut(), palette));
        let chart = (!used.bars.is_empty()).then(|| chart(&used, palette));
        let Changes { plus, minus, .. } = self.changes;
        let changed = (plus > 0 || minus > 0).then(|| {
            let part = |text: String, color| div().text_color(gpui::rgb(color)).child(code(text));
            div()
                .flex()
                .gap(px(6.0))
                .child(part(format!("+{plus}"), 0x4c_c3_8a))
                .child(part(format!("-{minus}"), 0xe5_73_5f))
        });
        let rows = div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .children((!folder.is_empty()).then(|| line("Folder", code(folder), palette)))
            .children(branch.map(|branch| line("Branch", code(branch), palette)))
            .children(model.map(|model| line("Model", label(model).cut(), palette)))
            .children(changed.map(|changed| line("Changes", changed, palette)))
            .children(use_line);
        let card = div()
            .id("card")
            .occlude()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(WIDTH))
            .pt(px(12.0))
            .px(px(14.0))
            .pb(px(11.0))
            .rounded(px(12.0))
            .bg(hsla(palette.theme.color.surface.float))
            .shadow(float_shadows(palette))
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                let on = *on;
                let _ = this.sidebar.update(cx, |sidebar, cx| {
                    if on {
                        sidebar.card_closes = Task::ready(());
                    } else {
                        sidebar.close_card_soon(cx);
                    }
                });
            }))
            .child(self.head(&row, session.title, palette))
            .child(
                div()
                    .child(
                        div()
                            .h(palette.hairline())
                            .mb(px(10.0))
                            .bg(palette.fg(0.12)),
                    )
                    .child(rows),
            )
            .children(chart);
        let coming = Animation::new(COMES).with_easing(curve(easing::SETTLE));
        let card = div().relative().child(card).with_animation(
            SharedString::from(self.id.clone()),
            coming,
            |card, time| card.opacity(time).left(px(-3.0 * (1.0 - time))),
        );
        anchored()
            .anchor(Anchor::TopLeft)
            .position(point(self.beside.right() + px(10.0), self.beside.top()))
            .snap_to_window_with_margin(px(5.0))
            .child(card)
            .into_any_element()
    }
}
