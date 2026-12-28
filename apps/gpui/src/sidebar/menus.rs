//! The menus of a session and of the whole list
//! (`layout/session-context-menu.tsx`, `ListMenu` in `layout/sidebar.tsx`).

use fleetify_desktop::system;
use fleetify_host::chat_export::Format;
use fleetify_viewmodel::fleet::panel::is_running;
use fleetify_viewmodel::sessions::list::{GroupBy, Row};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Pixels, Point, SharedString, Window,
};
use serde_json::Value;

use super::Sidebar;
use crate::feedback;
use crate::session_actions;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::title_bar::SORTS;
use crate::ui::menu::{coming_in, float, note, page, row, separator, Kind, MenuRow};

const WIDTH: f32 = 240.0;

const GROUPS: [(GroupBy, &str); 3] = [
    (GroupBy::Project, "Project"),
    (GroupBy::Status, "Status"),
    (GroupBy::None, "None"),
];

fn named<T: PartialEq + Copy>(names: &[(T, &'static str)], value: T) -> &'static str {
    let named = names.iter().find(|(of, _)| *of == value);
    named.map_or("", |(_, name)| *name)
}

impl Sidebar {
    pub(super) fn open_list_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_card(cx);
        let menu = cx.new(|cx| ListMenu {
            state: self.state.clone(),
            at,
            page: ListPage::Main,
            focus: cx.focus_handle(),
        });
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
    }

    pub(super) fn open_session_menu(
        &mut self,
        row: &Row,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_card(cx);
        let of = Of {
            id: row.id.clone(),
            pinned: row.pinned,
            nest: row.nest,
            nest_folded: row.nest_folded,
        };
        open_menu(&self.state, of, at, Opener::List, window, cx);
    }
}

pub type Rename = Box<dyn Fn(&mut Window, &mut App)>;
type Clear = Box<dyn Fn(&mut App)>;

/// What the menu does in the header of the session's chat.
pub struct FromHeader {
    /// Changes the title in place.
    pub rename: Rename,
    /// Empties the chat, when it holds something.
    pub clear: Option<Clear>,
}

/// Where a session's menu is opened from, which says what is in it.
pub enum Opener {
    /// The sidebar.
    List,
    /// The header of the session's chat.
    Header(FromHeader),
    /// Fleet's panel, which leaves out what the session has on the map.
    Panel,
}

/// Opens the menu of a session, in the list or not.
pub fn open_session_menu(
    state: &Entity<AppState>,
    session_id: &str,
    at: Point<Pixels>,
    from: Opener,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(pinned) = state.read(cx).session(session_id).map(|one| one.pinned) else {
        return;
    };
    let of = Of {
        id: session_id.to_owned(),
        pinned,
        nest: 0,
        nest_folded: false,
    };
    open_menu(state, of, at, from, window, cx);
}

fn open_menu(
    state: &Entity<AppState>,
    of: Of,
    at: Point<Pixels>,
    from: Opener,
    window: &mut Window,
    cx: &mut App,
) {
    let menu = cx.new(|cx| SessionMenu {
        state: state.clone(),
        of,
        at,
        page: SessionPage::Main,
        editors: None,
        from,
        focus: cx.focus_handle(),
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListPage {
    Main,
    Group,
    Sort,
}

/// How the list is set up, and what is done to all of it.
struct ListMenu {
    state: Entity<AppState>,
    at: Point<Pixels>,
    page: ListPage,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for ListMenu {}

impl Focusable for ListMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ListMenu {
    /// A row that closes the menu and does something.
    fn run(
        &self,
        row: MenuRow,
        run: impl Fn(&Entity<AppState>, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> MenuRow {
        row.on_press(cx.listener(move |this, _, window, cx| {
            cx.emit(DismissEvent);
            run(&this.state, window, cx);
        }))
    }

    fn turn(&self, row: MenuRow, to: ListPage, cx: &mut Context<Self>) -> MenuRow {
        row.on_press(cx.listener(move |this, _, _, cx| {
            this.page = to;
            cx.notify();
        }))
    }

    fn main(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let (options, count) = {
            let list = self.state.read(cx).list();
            (list.options.clone(), list.places.len())
        };
        let words = |name: &str| row(Kind::Words, name.to_owned());
        let grouped = named(&GROUPS, options.group_by);
        let sorted = named(&SORTS, options.sort_by);
        div()
            .child(self.run(
                words("New session"),
                |state, _, cx| state.update(cx, |state, cx| state.new_session(cx)),
                cx,
            ))
            .child(separator(Kind::Words, palette))
            .child(self.turn(words("Group by").note(grouped).more(), ListPage::Group, cx))
            .child(self.turn(words("Sort by").note(sorted).more(), ListPage::Sort, cx))
            .child(self.run(
                words("Collapse all").disabled(options.group_by == GroupBy::None),
                |state, _, cx| state.read(cx).vm.fold_all_groups(true),
                cx,
            ))
            .child(self.run(
                words("Expand all").disabled(options.folded_groups.is_empty()),
                |state, _, cx| state.read(cx).vm.fold_all_groups(false),
                cx,
            ))
            .child(separator(Kind::Words, palette))
            .child(self.run(
                words(&format!("Archive all ({count})")),
                |state, _, cx| state.update(cx, |state, cx| state.archive_all(cx)),
                cx,
            ))
            .child(self.run(
                words(&format!("Delete all sessions ({count})")).danger(),
                session_actions::delete_all,
                cx,
            ))
    }

    fn choices(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let options = self.state.read(cx).list().options.clone();
        let by_group = self.page == ListPage::Group;
        let title = if by_group { "Group by" } else { "Sort by" };
        let back = self.turn(row(Kind::Words, title).back(), ListPage::Main, cx);
        let choices = div().child(back).child(separator(Kind::Words, palette));
        if by_group {
            choices.children(GROUPS.map(|(by, name)| {
                row(Kind::Words, name)
                    .ticked(options.group_by == by)
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.state.read(cx).vm.group_by(by);
                    }))
            }))
        } else {
            choices.children(SORTS.map(|(by, name)| {
                row(Kind::Words, name)
                    .ticked(options.sort_by == by)
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.state.read(cx).vm.sort_by(by);
                    }))
            }))
        }
    }
}

impl Render for ListMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (id, content) = match self.page {
            ListPage::Main => ("main", self.main(palette, cx)),
            ListPage::Group => ("group", self.choices(palette, cx)),
            ListPage::Sort => ("sort", self.choices(palette, cx)),
        };
        let within = window.viewport_size();
        let left = self.at.x.min(within.width - px(250.0)).max(px(8.0));
        let top = self.at.y.min(within.height - px(290.0)).max(px(8.0));
        let menu = float("list-menu", palette)
            .track_focus(&self.focus)
            .left(left)
            .top(top)
            .w(px(WIDTH))
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.page == ListPage::Main {
                    cx.emit(DismissEvent);
                } else {
                    this.page = ListPage::Main;
                    cx.notify();
                }
            }))
            .child(page(id, content));
        coming_in("list-menu-in", menu)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionPage {
    Main,
    OpenIn,
    Export,
}

/// The session a menu is of, and how many the list nests below it.
struct Of {
    id: String,
    pinned: bool,
    nest: usize,
    nest_folded: bool,
}

/// What the system calls the app that shows folders.
pub const FILES: &str = if cfg!(target_os = "macos") {
    "Finder"
} else if cfg!(windows) {
    "File Explorer"
} else {
    "Files"
};

/// What can be done with one session.
struct SessionMenu {
    state: Entity<AppState>,
    of: Of,
    at: Point<Pixels>,
    page: SessionPage,
    /// The editors on this machine, each with its id and name, once known.
    editors: Option<Vec<(String, SharedString)>>,
    from: Opener,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for SessionMenu {}

impl Focusable for SessionMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What a row or its letter does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    OpenChat,
    Pin,
    Rename,
    Fork,
    Nest,
    Stop,
    Restart,
    Reset,
    Archive,
    Delete,
    Export(Format),
    Clear,
    Feedback,
}

impl SessionMenu {
    fn is_active(&self, cx: &App) -> bool {
        let session = self.state.read(cx).session(&self.of.id);
        session
            .is_some_and(|session| matches!(&*session.status, "running" | "waiting" | "starting"))
    }

    /// Whether it has a turn to stop. The panel only offers that for one that
    /// goes on.
    fn can_stop(&self, cx: &App) -> bool {
        match self.from {
            Opener::List | Opener::Header(_) => self.is_active(cx),
            Opener::Panel => {
                let session = self.state.read(cx).session(&self.of.id);
                session.is_some_and(is_running)
            }
        }
    }

    /// Whether it can have another name. The backend knows Fleet's own session
    /// by the one that it has.
    fn can_rename(&self, cx: &App) -> bool {
        !self.state.read(cx).is_fleets(&self.of.id)
    }

    /// The session's folder, if it is on this machine.
    fn folder(&self, cx: &App) -> Option<String> {
        let session = self.state.read(cx).session(&self.of.id)?;
        if session.exec_mode == "ssh" {
            return None;
        }
        let worktree = session.worktree_path.clone();
        let folder = worktree
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| session.project_path.clone());
        (!folder.is_empty()).then_some(folder)
    }

    /// Closes the menu and does what was picked.
    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let state = self.state.clone();
        let Some(session) = state.read(cx).session(&self.of.id).cloned() else {
            return;
        };
        let id = &session.id;
        match action {
            Action::OpenChat => state.update(cx, |state, cx| state.open_chat(id, cx)),
            // What the row said, whatever changed since.
            Action::Pin => state.read(cx).pin(id, !self.of.pinned),
            Action::Rename => match &self.from {
                Opener::Header(from) => (from.rename)(window, cx),
                Opener::List | Opener::Panel => {
                    session_actions::rename(&state, &session, window, cx)
                }
            },
            Action::Clear => {
                if let Opener::Header(FromHeader {
                    clear: Some(clear), ..
                }) = &self.from
                {
                    clear(cx);
                }
            }
            Action::Feedback => feedback::open(&state, window, cx),
            Action::Fork => state.update(cx, |state, cx| state.fork(id, cx)),
            Action::Nest => state.read(cx).vm.fold_nest(id, !self.of.nest_folded),
            Action::Stop => state.read(cx).stop(id),
            Action::Restart => state.read(cx).restart(id),
            Action::Reset => session_actions::reset(&state, &session, window, cx),
            Action::Archive => state.update(cx, |state, cx| state.archive(id, cx)),
            Action::Delete => session_actions::delete(&state, &session, window, cx),
            Action::Export(format) => session_actions::export(&state, &session, format, window, cx),
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        if self.page != SessionPage::Main || held.control || held.alt || held.platform {
            return;
        }
        let has_all = !matches!(self.from, Opener::Panel);
        let action = match event.keystroke.key.as_str() {
            "r" if self.can_rename(cx) => Action::Rename,
            "d" => Action::Delete,
            "s" if self.can_stop(cx) => Action::Stop,
            "p" if has_all => Action::Pin,
            "f" if has_all => Action::Fork,
            "a" if has_all => Action::Archive,
            _ => return,
        };
        cx.stop_propagation();
        self.act(action, window, cx);
    }

    fn row(&self, name: &str, action: Action, cx: &mut Context<Self>) -> MenuRow {
        row(Kind::Words, name.to_owned())
            .on_press(cx.listener(move |this, _, window, cx| this.act(action, window, cx)))
    }

    fn turn(&self, row: MenuRow, to: SessionPage, cx: &mut Context<Self>) -> MenuRow {
        row.on_press(cx.listener(move |this, _, _, cx| {
            this.page = to;
            if to == SessionPage::OpenIn && this.editors.is_none() {
                this.find_editors(cx);
            }
            cx.notify();
        }))
    }

    fn find_editors(&self, cx: &mut Context<Self>) {
        let found = self.state.read(cx).runtime.spawn(system::detect_editors());
        cx.spawn(async move |this, cx| {
            let found = found.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.editors = Some(editors(&found));
                cx.notify();
            });
        })
        .detach();
    }

    /// The rows in Fleet's panel.
    fn short(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let words = |name: &str| row(Kind::Words, name.to_owned());
        let folder = self.folder(cx).is_some();
        let (can_rename, can_stop) = (self.can_rename(cx), self.can_stop(cx));
        div()
            .child(self.row("Open chat", Action::OpenChat, cx))
            .when(folder, |menu| {
                menu.child(self.turn(words("Open in").more(), SessionPage::OpenIn, cx))
            })
            .child(separator(Kind::Words, palette))
            .when(can_rename, |menu| {
                menu.child(self.row("Rename", Action::Rename, cx).key("R"))
            })
            .child(self.turn(words("Export").more(), SessionPage::Export, cx))
            .when(can_stop, |menu| {
                menu.child(separator(Kind::Words, palette))
                    .child(self.row("Stop agent", Action::Stop, cx).key("S"))
            })
            .child(separator(Kind::Words, palette))
            .child(self.row("Delete", Action::Delete, cx).key("D").danger())
    }

    fn main(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let from_header = match &self.from {
            Opener::Panel => return self.short(palette, cx),
            Opener::Header(from) => Some(from),
            Opener::List => None,
        };
        let words = |name: &str| row(Kind::Words, name.to_owned());
        let folder = self.folder(cx).is_some();
        let nest = if self.of.nest_folded {
            "Show nested sessions"
        } else {
            "Hide nested sessions"
        };
        let pin = if self.of.pinned { "Unpin" } else { "Pin" };
        let can_clear = from_header.is_some_and(|from| from.clear.is_some());
        div()
            .when(folder, |menu| {
                let open_in = self.turn(words("Open in").more(), SessionPage::OpenIn, cx);
                menu.child(open_in).child(separator(Kind::Words, palette))
            })
            .child(self.row(pin, Action::Pin, cx).key("P"))
            .child(self.row("Rename", Action::Rename, cx).key("R"))
            .child(self.row("Fork", Action::Fork, cx).key("F"))
            .when(self.of.nest > 0, |menu| {
                let count = self.of.nest.to_string();
                menu.child(self.row(nest, Action::Nest, cx).note(count))
            })
            .child(self.turn(words("Export").more(), SessionPage::Export, cx))
            .when(from_header.is_some(), |menu| {
                menu.child(self.row("Send feedback", Action::Feedback, cx))
            })
            .child(separator(Kind::Words, palette))
            .when(can_clear, |menu| {
                menu.child(self.row("Clear chat", Action::Clear, cx))
            })
            .when(self.can_stop(cx), |menu| {
                menu.child(self.row("Stop agent", Action::Stop, cx).key("S"))
            })
            .child(self.row("Restart agent", Action::Restart, cx))
            .child(self.row("Reset session", Action::Reset, cx))
            .child(separator(Kind::Words, palette))
            .child(self.row("Archive", Action::Archive, cx).key("A"))
            .child(self.row("Delete", Action::Delete, cx).key("D").danger())
    }

    fn open_in(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let menu = div()
            .child(self.turn(row(Kind::Words, "Open in").back(), SessionPage::Main, cx))
            .child(separator(Kind::Words, palette))
            .child(
                row(Kind::Words, FILES).on_press(cx.listener(|this, _, _, cx| {
                    if let Some(folder) = this.folder(cx) {
                        let runtime = &this.state.read(cx).runtime;
                        runtime.spawn(async { tell(system::open_path(folder).await) });
                    }
                    cx.emit(DismissEvent);
                })),
            );
        let Some(editors) = &self.editors else {
            return menu.child(note("Looking for editors…", palette));
        };
        menu.children(editors.iter().map(|(id, name)| {
            let id = id.clone();
            row(Kind::Words, name.clone()).on_press(cx.listener(move |this, _, _, cx| {
                if let Some(folder) = this.folder(cx) {
                    let (runtime, id) = (&this.state.read(cx).runtime, id.clone());
                    runtime.spawn(async { tell(system::open_in_editor(id, folder).await) });
                }
                cx.emit(DismissEvent);
            }))
        }))
    }

    fn export(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .child(self.turn(row(Kind::Words, "Export").back(), SessionPage::Main, cx))
            .child(separator(Kind::Words, palette))
            .child(self.row("Markdown", Action::Export(Format::Markdown), cx))
            .child(self.row("JSON", Action::Export(Format::Json), cx))
    }
}

/// The editors in the answer of `detect_editors`.
fn editors(found: &Value) -> Vec<(String, SharedString)> {
    let editors = found["editors"].as_array().into_iter().flatten();
    editors
        .filter_map(|editor| {
            let id = editor["id"].as_str()?;
            let name = editor["label"].as_str()?;
            Some((id.to_owned(), SharedString::new(name)))
        })
        .collect()
}

/// Notes that the system didn't open something.
fn tell(answer: Value) {
    if answer["ok"] != true {
        tracing::warn!(error = %answer["error"], "couldn't open a session's folder");
    }
}

impl Render for SessionMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (id, content) = match self.page {
            SessionPage::Main => ("main", self.main(palette, cx)),
            SessionPage::OpenIn => ("open", self.open_in(palette, cx)),
            SessionPage::Export => ("export", self.export(palette, cx)),
        };
        // Near the window's bottom it opens upwards.
        let within = window.viewport_size();
        let height = px(330.0);
        let up = self.at.y + height > within.height - px(12.0);
        let top = if up { self.at.y - height } else { self.at.y };
        let menu = float("session-menu", palette)
            .track_focus(&self.focus)
            .left(self.at.x.min(within.width - px(248.0)))
            .top(top.max(px(8.0)))
            .w(px(WIDTH))
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.page == SessionPage::Main {
                    cx.emit(DismissEvent);
                } else {
                    this.page = SessionPage::Main;
                    cx.notify();
                }
            }))
            .child(page(id, content));
        coming_in("session-menu-in", menu)
    }
}
