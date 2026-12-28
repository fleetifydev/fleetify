//! A menu under a button of a view, whose rows do one thing each
//! (`MenuButton` in `workspace/panes/diff-view.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, prelude::*, px, App, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, MouseDownEvent, Pixels, Role, SharedString, Window,
};

use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::menu::{coming_in, float, row, separator, Kind};

const WIDTH: f32 = 240.0;

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// A row, or a line between two.
pub enum Entry {
    Row {
        name: SharedString,
        note: Option<SharedString>,
        is_ticked: bool,
        act: Act,
    },
    Line,
}

impl Entry {
    pub fn new(
        name: impl Into<SharedString>,
        act: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self::Row {
            name: name.into(),
            note: None,
            is_ticked: false,
            act: Rc::new(act),
        }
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

/// Where the button is that a menu belongs to.
pub type At = Rc<Cell<Bounds<Pixels>>>;

/// Keeps where the button is that this is put into.
pub fn placed(at: &At) -> impl IntoElement {
    let at = at.clone();
    canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
        .absolute()
        .inset_0()
}

pub struct QuickMenu {
    of: gpui::WeakEntity<Self>,
    entries: Vec<Entry>,
    at: At,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for QuickMenu {}

impl Focusable for QuickMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens it under the button that is `at` there.
pub fn open(
    state: &Entity<AppState>,
    at: At,
    entries: Vec<Entry>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<QuickMenu> {
    let menu = cx.new(|cx| QuickMenu {
        of: cx.weak_entity(),
        entries,
        at,
        focus: cx.focus_handle(),
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
    menu
}

impl Render for QuickMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let rows = self.entries.iter().map(|entry| match entry {
            Entry::Line => separator(Kind::Words, palette).into_any_element(),
            Entry::Row {
                name,
                note,
                is_ticked,
                act,
            } => {
                let shown = row(Kind::Words, name.clone());
                let shown = match note {
                    Some(note) => shown.note(note.clone()),
                    None => shown,
                };
                let (menu, act) = (self.of.clone(), act.clone());
                let shown = shown.ticked(*is_ticked).on_press(move |_, window, cx| {
                    let _ = menu.update(cx, |_, cx| cx.emit(DismissEvent));
                    // After the menu gave the keyboard back.
                    let act = act.clone();
                    window.defer(cx, move |window, cx| act(window, cx));
                });
                shown.into_any_element()
            }
        });
        let button = self.at.get();
        let own = self.at.clone();
        let menu = float("quick menu", palette)
            .role(Role::Menu)
            .track_focus(&self.focus)
            .top(button.bottom() + px(4.0))
            .left((button.right() - px(WIDTH)).max(px(8.0)))
            .w(px(WIDTH))
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !own.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(rows);
        coming_in("quick menu coming", menu)
    }
}
