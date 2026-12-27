//! A menu under a button of a view, or where the pointer is, whose rows do one
//! thing each or lead to a page of more (`MenuButton` in
//! `workspace/panes/diff-view.tsx`, `FloatMenu` in `files-view.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, prelude::*, px, AnyElement, App, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, MouseDownEvent, Pixels, Point, Role, SharedString, Window,
};

use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::menu::{coming_in, float, row, separator, Kind};

pub type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// A row, or a line between two.
pub enum Entry {
    Row {
        name: SharedString,
        note: Option<SharedString>,
        key: Option<SharedString>,
        is_ticked: bool,
        is_disabled: bool,
        act: Does,
    },
    Line,
}

/// What a row does.
pub enum Does {
    Act(Act),
    /// Turns something on or off, and the menu stays.
    Turn(bool, Act),
    /// Shows these instead.
    Page(Vec<Entry>),
}

impl Entry {
    pub fn new(
        name: impl Into<SharedString>,
        act: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self::Row {
            name: name.into(),
            note: None,
            key: None,
            is_ticked: false,
            is_disabled: false,
            act: Does::Act(Rc::new(act)),
        }
    }

    pub fn page(name: impl Into<SharedString>, page: Vec<Self>) -> Self {
        let mut entry = Self::new(name, |_, _| {});
        if let Self::Row { act, .. } = &mut entry {
            *act = Does::Page(page);
        }
        entry
    }

    /// What can be on or off.
    pub fn switch(
        name: impl Into<SharedString>,
        is_on: bool,
        turn: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let mut entry = Self::new(name, |_, _| {});
        if let Self::Row { act, .. } = &mut entry {
            *act = Does::Turn(is_on, Rc::new(turn));
        }
        entry
    }

    /// The keys that do the same.
    pub fn keyed(mut self, keys: impl Into<SharedString>) -> Self {
        if let Self::Row { key, .. } = &mut self {
            *key = Some(keys.into());
        }
        self
    }

    pub fn disabled(mut self, is: bool) -> Self {
        if let Self::Row { is_disabled, .. } = &mut self {
            *is_disabled = is;
        }
        self
    }

    pub fn noted(mut self, says: impl Into<SharedString>) -> Self {
        if let Self::Row { note, .. } = &mut self {
            *note = Some(says.into());
        }
        self
    }

    pub fn ticked(mut self, is_on: bool) -> Self {
        if let Self::Row { is_ticked, .. } = &mut self {
            *is_ticked = is_on;
        }
        self
    }
}

/// How high a row is.
const ROW: f32 = 30.0;

/// Where the button is that a menu belongs to.
pub type At = Rc<Cell<Bounds<Pixels>>>;

/// Keeps where the button is that this is put into.
pub fn placed(at: &At) -> impl IntoElement {
    let at = at.clone();
    canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
        .absolute()
        .inset_0()
}

/// Where a menu is, and how wide.
#[derive(Clone)]
pub enum Spot {
    /// So far under a button, with its right edge.
    Under(At, f32),
    /// With its corner where the pointer is.
    At(Point<Pixels>),
}

pub struct QuickMenu {
    of: gpui::WeakEntity<Self>,
    entries: Vec<Entry>,
    /// Which row led to the page that shows.
    page: Option<usize>,
    spot: Spot,
    width: f32,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for QuickMenu {}

impl Focusable for QuickMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn open(
    state: &Entity<AppState>,
    spot: Spot,
    width: f32,
    entries: Vec<Entry>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<QuickMenu> {
    let menu = cx.new(|cx| QuickMenu {
        of: cx.weak_entity(),
        entries,
        page: None,
        spot,
        width,
        focus: cx.focus_handle(),
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
    menu
}

impl QuickMenu {
    fn row(&self, nth: usize, entry: &Entry, palette: Palette) -> AnyElement {
        let Entry::Row {
            name,
            note,
            key,
            is_ticked,
            is_disabled,
            act,
        } = entry
        else {
            return separator(Kind::Words, palette).into_any_element();
        };
        let mut shown = row(Kind::Words, name.clone())
            .ticked(*is_ticked)
            .disabled(*is_disabled);
        if let Some(note) = note {
            shown = shown.note(note.clone());
        }
        if let Some(key) = key {
            shown = shown.key(key.clone());
        }
        let menu = self.of.clone();
        let shown = match act {
            Does::Act(act) => {
                let act = act.clone();
                shown.on_press(move |_, window, cx| {
                    let _ = menu.update(cx, |_, cx| cx.emit(DismissEvent));
                    // After the menu gave the keyboard back.
                    let act = act.clone();
                    window.defer(cx, move |window, cx| act(window, cx));
                })
            }
            Does::Turn(is_on, act) => {
                let act = act.clone();
                shown.switched(*is_on).on_press(move |_, window, cx| {
                    act(window, cx);
                    let _ = menu.update(cx, |this, cx| this.turned(nth, cx));
                })
            }
            Does::Page(_) => shown.more().on_press(move |_, _, cx| {
                let _ = menu.update(cx, |this, cx| {
                    this.page = Some(nth);
                    cx.notify();
                });
            }),
        };
        shown.into_any_element()
    }

    /// A row of the page that shows was turned on or off.
    fn turned(&mut self, nth: usize, cx: &mut Context<Self>) {
        let page = match self.page.and_then(|page| self.entries.get_mut(page)) {
            Some(Entry::Row {
                act: Does::Page(page),
                ..
            }) => page,
            _ => &mut self.entries,
        };
        if let Some(Entry::Row {
            act: Does::Turn(is_on, _),
            ..
        }) = page.get_mut(nth)
        {
            *is_on = !*is_on;
        }
        cx.notify();
    }

    /// The page that shows, with its name, or the first one.
    fn shown(&self) -> (Option<SharedString>, &[Entry]) {
        let row = self.page.and_then(|nth| self.entries.get(nth));
        match row {
            Some(Entry::Row {
                name,
                act: Does::Page(page),
                ..
            }) => (Some(name.clone()), page),
            _ => (None, &self.entries),
        }
    }
}

impl Render for QuickMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (title, entries) = self.shown();
        let back = title.map(|title| {
            let menu = self.of.clone();
            row(Kind::Words, title).back().on_press(move |_, _, cx| {
                let _ = menu.update(cx, |this, cx| {
                    this.page = None;
                    cx.notify();
                });
            })
        });
        let line = back.is_some().then(|| separator(Kind::Words, palette));
        let entries = entries.iter().enumerate();
        let rows: Vec<_> = entries
            .map(|(nth, entry)| self.row(nth, entry, palette))
            .collect();
        let view = window.viewport_size();
        let edge = px(8.0);
        let (top, left) = match &self.spot {
            Spot::Under(at, below) => {
                let button = at.get();
                let top = button.bottom() + px(*below);
                // Where there is no room for it, it goes over the button.
                let high = px(ROW * self.entries.len() as f32 + 12.0);
                let over = button.top() - px(*below) - high;
                let has_room = top + high <= view.height || over < edge;
                (
                    if has_room { top } else { over },
                    button.right() - px(self.width),
                )
            }
            Spot::At(point) => (point.y, point.x),
        };
        let left = left.min(view.width - px(self.width) - edge).max(edge);
        let button = match &self.spot {
            Spot::Under(at, _) => Some(at.clone()),
            Spot::At(_) => None,
        };
        let menu = float("quick menu", palette)
            .role(Role::Menu)
            .track_focus(&self.focus)
            .top(top.min(view.height - px(40.0)))
            .left(left)
            .w(px(self.width))
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                let is_on_button = button
                    .as_ref()
                    .is_some_and(|button| button.get().contains(&event.position));
                if !is_on_button {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.page.take().is_some() {
                    cx.notify();
                } else {
                    cx.emit(DismissEvent);
                }
            }))
            .children(back)
            .children(line)
            .children(rows);
        coming_in("quick menu coming", menu)
    }
}
