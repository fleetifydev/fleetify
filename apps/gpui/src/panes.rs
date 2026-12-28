//! Chats side by side (`chat/chat-surface.tsx`, `chat/split-pane-grid.tsx`), and
//! what a session that is dragged from the sidebar does over a chat.

use std::cell::Cell;
use std::rc::Rc;

use fleetify_viewmodel::panes::Zone;
use gpui::{
    canvas, div, prelude::*, px, rgb, AnyElement, Bounds, Context, CursorStyle, Div, DragMoveEvent,
    Empty, Entity, FocusHandle, Focusable, FontWeight, Hsla, MouseButton, Pixels, SharedString,
    Subscription, Window,
};

use crate::chat::ChatPage;
use crate::sidebar::Dragged;
use crate::state::{AppState, PAGE_GAP};
use crate::theme::{hsla, palette, Palette};
use crate::title_bar;
use crate::ui::text::label;
use crate::workspace::WorkspacePanel;

/// The room between two, which can be dragged where they are beside each other.
const BETWEEN: f32 = 6.0;
/// How much of one its chat has while something is open beside it.
const CHAT: f32 = 0.6;
const BLUE: u32 = 0x60_a5_fa;

/// The edge after this place is dragged.
struct Edge(usize);

struct Pane {
    session: String,
    chat: Entity<ChatPage>,
    /// What is open beside it, from when it is first open.
    workspace: Option<Entity<WorkspacePanel>>,
    /// Around all of it.
    focus: FocusHandle,
    /// Where it was drawn.
    at: Rc<Cell<Bounds<Pixels>>>,
    _entered: Subscription,
}

/// The chat that shows, or several.
pub struct Panes {
    state: Entity<AppState>,
    panes: Vec<Pane>,
    /// The one that has all of the page, with its session.
    alone: Option<(Entity<ChatPage>, String)>,
    /// The session of the chat that something is dragged over, and where.
    over: Option<(String, Zone)>,
    /// The edge that is dragged.
    edge: Option<usize>,
    /// The session that the keyboard was given to last.
    entered: Option<String>,
}

impl Panes {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            panes: Vec::new(),
            alone: None,
            over: None,
            edge: None,
            entered: None,
        }
    }

    /// Shows one chat alone, or none.
    pub fn show(&mut self, chat: Option<(Entity<ChatPage>, String)>) {
        self.panes.clear();
        self.entered = None;
        self.alone = chat;
    }

    /// Another page shows. The chats that are side by side wait for their return,
    /// with what goes on beside them.
    pub fn rest(&mut self) {
        self.entered = None;
        self.alone = None;
    }

    /// The chat of a session that was among others until now.
    pub fn left(&self, session: &str) -> Option<Entity<ChatPage>> {
        let pane = self.panes.iter().find(|pane| pane.session == session);
        pane.map(|pane| pane.chat.clone())
    }

    /// Has the chats that are side by side, and gives the one that the keys are
    /// for. `had` was alone until now.
    pub fn split(
        &mut self,
        mut had: Option<Entity<ChatPage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ChatPage>> {
        self.alone = None;
        let now = self.state.read(cx).panes.clone();
        let mut before = std::mem::take(&mut self.panes);
        for session in &now.sessions {
            let is_it = |pane: &Pane| pane.session == *session;
            let pane = match before.iter().position(is_it) {
                Some(at) => before.remove(at),
                None => {
                    let own = had.take_if(|had| had.read(cx).is_of(session, None));
                    self.pane(session, own, window, cx)
                }
            };
            self.panes.push(pane);
        }
        let focused = self.panes.get(now.focused as usize)?;
        if self.entered.as_ref() != Some(&focused.session) {
            self.entered = Some(focused.session.clone());
            if !focused.focus.contains_focused(window, cx) {
                let composer = focused.chat.read(cx).composer_view().clone();
                composer.focus_handle(cx).focus(window, cx);
            }
        }
        Some(focused.chat.clone())
    }

    fn pane(
        &self,
        session: &str,
        had: Option<Entity<ChatPage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pane {
        let focus = cx.focus_handle();
        let own = session.to_owned();
        let entered = cx.on_focus_in(&focus, window, move |this, _, cx| {
            this.entered = Some(own.clone());
            this.state
                .update(cx, |state, cx| state.focus_pane(&own, cx));
        });
        let state = self.state.clone();
        Pane {
            session: session.to_owned(),
            chat: had
                .unwrap_or_else(|| cx.new(|cx| ChatPage::new(state, session, None, window, cx))),
            workspace: None,
            focus,
            at: Rc::default(),
            _entered: entered,
        }
    }

    /// The workspace beside the focused chat, for a view that gets the keyboard.
    pub fn workspace(&mut self, cx: &mut Context<Self>) -> Option<Entity<WorkspacePanel>> {
        let at = self.state.read(cx).panes.focused as usize;
        let state = &self.state;
        let pane = self.panes.get_mut(at)?;
        let make = || cx.new(|cx| WorkspacePanel::new(state.clone(), &pane.session, cx));
        Some(pane.workspace.get_or_insert_with(make).clone())
    }

    fn dragged(
        &mut self,
        session: &str,
        event: &DragMoveEvent<Dragged>,
        is_split: bool,
        cx: &mut Context<Self>,
    ) {
        let at = event.event.position;
        let is_mine = matches!(&self.over, Some((over, _)) if over == session);
        let over = event.bounds.contains(&at).then(|| {
            let from_left = f32::from(at.x - event.bounds.left());
            let width = f32::from(event.bounds.size.width);
            Zone::at(from_left.into(), width.into(), is_split)
        });
        let next = match over {
            Some(zone) => Some((session.to_owned(), zone)),
            None if is_mine => None,
            None => return,
        };
        if self.over != next {
            self.over = next;
            cx.notify();
        }
    }

    /// Lets a session be dropped onto the chat of `session`.
    fn takes(&self, session: &str, is_split: bool, shown: Div, cx: &mut Context<Self>) -> Div {
        let over = self.over.as_ref().filter(|_| cx.has_active_drag());
        let zone = over.filter(|(over, _)| over == session).map(|(_, z)| *z);
        let (moved, dropped) = (session.to_owned(), session.to_owned());
        let target = zone.map(|zone| {
            // Over all of it: what has a part of the page would keep the drop.
            highlight(zone, is_split).occlude().on_drop(cx.listener(
                move |this, dragged: &Dragged, _, cx| {
                    this.over = None;
                    // A session that isn't started yet has nothing to stand beside.
                    let is_draft = this.state.read(cx).draft().is_some();
                    this.state.update(cx, |state, cx| {
                        if is_draft {
                            state.open_chat(&dragged.0, cx);
                        } else {
                            state.drop_in(&dropped, zone, &dragged.0, cx);
                        }
                    });
                },
            ))
        });
        shown
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                    this.dragged(&moved, event, is_split, cx);
                }),
            )
            .children(target)
    }

    fn grid(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (room, high) = {
            let state = self.state.read(cx);
            let sidebar = if state.sidebar_open {
                state.sidebar_width
            } else {
                0.0
            };
            let view = window.viewport_size();
            let high = f32::from(view.height) - title_bar::HEIGHT;
            (f32::from(view.width) - sidebar - PAGE_GAP, high)
        };
        let now = self.state.read(cx).panes.clone();
        let columns = now.columns(room.into());
        let rows = self.panes.len().div_ceil(columns);
        let high = (high - BETWEEN * (rows - 1) as f32) / rows as f32;
        let mut grid = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(BETWEEN));
        for row in 0..rows {
            let places = row * columns..((row + 1) * columns).min(self.panes.len());
            let all: f64 = now.shares[places.clone()].iter().sum();
            let free = room - BETWEEN * (places.len() - 1) as f32;
            let mut line = div().flex().flex_none().w(px(room)).h(px(high));
            for at in places.clone() {
                let width = free * (now.shares[at] / all) as f32;
                line = line.child(self.pane_at(at, width, palette, window, cx));
                if at + 1 < places.end {
                    line = line.child(self.edge(at, cx));
                }
            }
            grid = grid.child(line);
        }
        grid
    }

    fn pane_at(
        &mut self,
        at: usize,
        width: f32,
        palette: Palette,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (is_focused, is_open) = {
            let state = self.state.read(cx);
            let session = &self.panes[at].session;
            (
                state.panes.focused as usize == at,
                state.workspaces.is_open_beside(session),
            )
        };
        let state = self.state.clone();
        let pane = &mut self.panes[at];
        let session = pane.session.clone();
        // Without its border.
        let inner = width - 2.0;
        let room = if is_open { inner * CHAT } else { inner };
        pane.chat.update(cx, |chat, _| chat.set_room(Some(room)));
        let workspace = is_open.then(|| {
            let make = || cx.new(|cx| WorkspacePanel::new(state, &session, cx));
            pane.workspace.get_or_insert_with(make).clone()
        });
        let border = &palette.theme.color.border;
        let (place, focus) = (pane.at.clone(), pane.focus.clone());
        let chat = pane.chat.clone();
        let pressed = session.clone();
        let shown = div()
            .relative()
            .flex_none()
            .flex()
            .w(px(width))
            .h_full()
            .overflow_hidden()
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(if is_focused {
                border.strong
            } else {
                border.subtle
            }))
            .track_focus(&focus)
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                this.state
                    .update(cx, |state, cx| state.focus_pane(&pressed, cx));
            }))
            // Its composer has the keyboard, unless a part of it takes that.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(
                canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .child(div().flex().flex_none().w(px(room)).h_full().child(chat))
            .children(
                workspace.map(|workspace| div().flex_1().min_w_0().h_full().child(workspace)),
            );
        self.takes(&session, true, shown, cx).into_any_element()
    }

    /// What is between two that are beside each other.
    fn edge(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let is_dragged = self.edge == Some(at) && cx.has_active_drag();
        let color = |shown: bool| gpui::white().opacity(if shown { 0.35 } else { 0.0 });
        div()
            .id(("edge", at))
            .flex()
            .flex_none()
            .justify_center()
            .w(px(BETWEEN))
            .h_full()
            .cursor(CursorStyle::ResizeColumn)
            .on_drag(Edge(at), |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Edge>, _, cx| {
                    if event.drag(cx).0 != at {
                        return;
                    }
                    this.edge = Some(at);
                    let left = this.panes[at].at.get().left();
                    let right = this.panes[at + 1].at.get().right();
                    let whole = f32::from(right - left) - BETWEEN;
                    let own = f32::from(event.event.position.x - left) - BETWEEN / 2.0;
                    this.state.update(cx, |state, cx| {
                        state.panes.part(at, f64::from(own / whole.max(1.0)));
                        cx.notify();
                    });
                }),
            )
            .child(
                div()
                    .w(px(if is_dragged { 2.0 } else { 1.0 }))
                    .h_full()
                    .bg(color(is_dragged)),
            )
    }
}

/// Where a session goes that is dropped now.
fn highlight(zone: Zone, is_split: bool) -> Div {
    let blue = Hsla::from(rgb(BLUE));
    let (inset, radius, size) = if is_split {
        (6.0, 8.0, 10.5)
    } else {
        (8.0, 10.0, 11.5)
    };
    let strong = if zone == Zone::Center { 0.55 } else { 0.65 };
    let says = SharedString::from(zone.says(is_split));
    let place = div()
        .flex()
        .items_center()
        .justify_center()
        .h_full()
        .rounded(px(radius))
        .border_2()
        .border_dashed()
        .border_color(blue.opacity(strong))
        .bg(blue.opacity(if zone == Zone::Center { 0.1 } else { 0.12 }))
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(blue.opacity(0.95))
        .child(label(says));
    let part = if is_split { 0.4 } else { 0.5 };
    let around = div().absolute().inset_0().flex().p(px(inset));
    match zone {
        Zone::Center => around.child(place.w_full()),
        Zone::Left => around.child(place.w(gpui::relative(part))),
        Zone::Right => around.justify_end().child(place.w(gpui::relative(part))),
    }
}

impl Render for Panes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let shown = div().relative().flex().flex_1().min_w_0().h_full();
        let shown = match self.alone.clone() {
            Some((chat, session)) => self.takes(&session, false, shown.child(chat), cx),
            None if self.panes.is_empty() => shown,
            None => shown.child(self.grid(palette, window, cx)),
        };
        shown.into_any_element()
    }
}
