//! What a session's folder has changed (`workspace/panes/diff-view.tsx`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_desktop::system;
use fleetify_host::session_changes::{Changes, SessionChanges, Viewed};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Transcript};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::observe::Shown;
use fleetify_viewmodel::workspace::changes::{
    columns, counted, found, left_out, look_of, marks, search, unmodified, ChangedFile, FileLook,
    Kind, Line, Paint, Reading, Row, Scope, Status,
};
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, App, ClipboardItem,
    Context, DismissEvent, Div, Entity, Focusable as _, FontWeight, Hsla, MouseButton, Pixels,
    SharedString, Stateful, Task, Window,
};
use gpui_base::input::{Escape, InputEvent, InputState};
use gpui_base::motion::transition;

use super::quick_menu::{self, placed, At, Entry, QuickMenu, Spot};
use super::selecting::Selecting;
use super::tasks::measured;
use super::{empty, small_button};
use crate::assets::{mono, Icon};
use crate::chat::ink::{Ink, Kept};
use crate::chat::transcript::CopySelection;
use crate::sidebar::menus::FILES;
use crate::state::{open_file, AppState};
use crate::theme::{curve, hsla, mixed, palette, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::collapse::collapse;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::{Frame, Look, Wrap};
use crate::ui::scroll::{wide_thumb, HeldThumb, SmoothScroll, SIDEWAYS};
use crate::ui::text::{label, width_of};
use crate::ui::tooltip::titled;

const BAR: f32 = 44.0;
const HEAD: f32 = 40.0;
const LINE: f32 = 20.0;
const LETTERS: f32 = 12.5;
/// The columns of the numbers.
const NUMBER: f32 = 46.0;
/// Before and after a line's text.
const BEFORE: f32 = 6.0;
const AFTER: f32 = 16.0;
/// Over and under the lines of a file.
const OVER: f32 = 4.0;
const UNDER: f32 = 6.0;
const LIST: f32 = 240.0;
/// How wide its menus are.
const MENU: f32 = 240.0;
/// What is drawn over and under what shows.
const BEYOND: f32 = 200.0;
const LIST_COMES: Duration = Duration::from_millis(260);
const FOLDS: Duration = Duration::from_millis(300);

pub struct ChangesView {
    state: Entity<AppState>,
    session: String,
    /// None beside a session that isn't started yet.
    changes: Option<SessionChanges>,
    viewed: Viewed,
    scope: Scope,
    now: Arc<Changes>,
    reading: Reading,
    /// What shows of each file, and what colours it has.
    bodies: HashMap<Arc<str>, Rc<Body>>,
    paints: HashMap<Arc<str>, Painted>,
    /// How far the lines of a file are scrolled sideways.
    sideways: HashMap<Arc<str>, f32>,
    /// Whether the pointer does that, and where it took them.
    held: RefCell<HashMap<Arc<str>, HeldThumb>>,
    search: Entity<InputState>,
    is_searching: bool,
    has_list: bool,
    /// The chat that it is beside.
    chat: Shown<Transcript>,
    menu: Option<(Menu, Entity<QuickMenu>)>,
    compare_at: At,
    more_at: At,
    file_at: HashMap<Arc<str>, At>,
    selecting: Selecting,
    kept: Rc<Kept>,
    scroll: SmoothScroll,
    list_scroll: SmoothScroll,
    /// How wide all of it is.
    width: f32,
    _follows: Vec<Task<()>>,
}

/// Which menu is open.
#[derive(Clone, PartialEq)]
enum Menu {
    Compare,
    More,
    File(Arc<str>),
}

/// The rows of a file, with where each begins.
struct Body {
    rows: Vec<(f32, Row)>,
    height: f32,
    /// How many letters its longest line has.
    widest: usize,
}

#[derive(Default)]
struct Painted {
    paint: Option<Arc<Paint>>,
    /// What it is looked for: the version of the changes, whether the theme is
    /// dark, and whether the file was read whole.
    asked: Option<(usize, bool, bool)>,
}

/// What to compare, if the changes of the branch of `session` were asked for:
/// the branch, this time, unless the user picked something else for good.
fn asked_scope(state: &Entity<AppState>, session: &str, cx: &mut App) -> Option<Scope> {
    let is_mine = |asked: &mut String| *asked == session;
    let asked = state.update(cx, |state, _| state.for_changes.take_if(is_mine));
    asked?;
    let kept = state.read(cx).remembered.get().changes_scope;
    Some(if kept == Scope::Auto {
        Scope::Branch
    } else {
        kept
    })
}

/// The place of a row among all of them, for what is selected.
fn item(file: usize, row: usize) -> usize {
    (file << 32) | row
}

fn height_of(row: &Row) -> f32 {
    match row {
        Row::Note(_) | Row::More => 40.0,
        Row::Gap { .. } => 42.0,
        Row::Line(_) => LINE,
    }
}

impl Body {
    fn new(rows: Vec<Row>) -> Self {
        let mut at = OVER;
        let mut widest = 0;
        let rows = rows.into_iter().map(|row| {
            let top = at;
            at += height_of(&row);
            if let Row::Line(line) = &row {
                widest = widest.max(columns(&line.text));
            }
            (top, row)
        });
        let rows = rows.collect();
        Self {
            rows,
            height: at + UNDER,
            widest,
        }
    }
}

impl ChangesView {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = field("Find in changes", window, cx);
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.scroll.reset();
                cx.notify();
            }
        })
        .detach();
        let chat = state.update(cx, |state, cx| state.chat(session, cx));
        let follows = cx.spawn(async move |this, cx| follow_chat(chat, this, cx).await);
        cx.observe(&state, |this, _, cx| {
            if let Some(scope) = asked_scope(&this.state, &this.session, cx) {
                this.scope = scope;
                this.read();
                cx.notify();
            }
        })
        .detach();
        let scope = asked_scope(&state, session, cx);
        let own = state.read(cx);
        let kept = own.remembered.get().changes_scope;
        let (viewed, scope) = (own.viewed.clone(), scope.unwrap_or(kept));
        let changes = (session != draft::ID).then(|| {
            let (client, runtime) = (own.client.clone(), own.runtime.clone());
            SessionChanges::new(client, runtime, own.vm.clone(), session, scope)
        });
        let mut this = Self {
            state,
            session: session.to_owned(),
            changes,
            viewed,
            scope,
            now: Arc::default(),
            reading: Reading::default(),
            bodies: HashMap::new(),
            paints: HashMap::new(),
            sideways: HashMap::new(),
            held: RefCell::default(),
            search,
            is_searching: false,
            has_list: false,
            chat: Shown::default(),
            menu: None,
            compare_at: At::default(),
            more_at: At::default(),
            file_at: HashMap::new(),
            selecting: Selecting::new(cx),
            kept: Rc::default(),
            scroll: SmoothScroll::default(),
            list_scroll: SmoothScroll::default(),
            width: 0.0,
            _follows: vec![follows],
        };
        if let Some(changes) = &this.changes {
            let mut changed = changes.watch();
            this.now = changed.borrow_and_update().clone();
            this._follows.push(cx.spawn(async move |this, cx| {
                while changed.changed().await.is_ok() {
                    let now = changed.borrow_and_update().clone();
                    let told = this.update(cx, |this: &mut Self, cx| {
                        this.hear(now);
                        cx.notify();
                    });
                    if told.is_err() {
                        return;
                    }
                }
            }));
        }
        this
    }

    fn hear(&mut self, now: Arc<Changes>) {
        // The same files stay as the user left them.
        if now.version != self.now.version {
            self.reading.renew();
            self.bodies.clear();
            self.paints.clear();
            self.selecting.texts.clear();
        }
        self.now = now;
    }

    /// They show again: something may have changed them.
    pub fn come_back(&self) {
        if !self.now.is_loading {
            self.read();
        }
    }

    fn read(&self) {
        if let Some(changes) = &self.changes {
            changes.read(self.scope);
        }
    }

    fn compare(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| kept.changes_scope = scope);
        self.read();
        cx.notify();
    }

    fn query(&self, cx: &App) -> String {
        if self.is_searching {
            self.search.read(cx).value().to_string()
        } else {
            String::new()
        }
    }

    fn turn_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_searching = !self.is_searching;
        if self.is_searching {
            let focus = self.search.read(cx).focus_handle(cx);
            // The field has a place once it was drawn, and its row is open a bit.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| focus.focus(window, cx));
            });
        } else {
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        }
        cx.notify();
    }

    // ── The files ──

    fn whole_path(&self, path: &str) -> String {
        let place = self.now.place.as_ref();
        place.map_or_else(|| path.to_owned(), |place| place.file(path))
    }

    fn is_viewed(&self, path: &str) -> bool {
        self.viewed.has(&self.whole_path(path))
    }

    fn view(&mut self, path: &str, is_viewed: bool, cx: &mut Context<Self>) {
        self.viewed.mark(self.whole_path(path), is_viewed);
        if is_viewed {
            self.reading.fold(path, true);
        }
        cx.notify();
    }

    fn turn_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let is_folded = self.reading.is_folded(path);
        self.reading.fold(path, !is_folded);
        cx.notify();
    }

    fn body(&mut self, file: &ChangedFile) -> Rc<Body> {
        if let Some(known) = self.bodies.get(&file.path) {
            return known.clone();
        }
        let body = Rc::new(Body::new(self.reading.rows(file)));
        self.bodies.insert(file.path.clone(), body.clone());
        body
    }

    /// Reads the file, if it wasn't yet, and has more of it show.
    fn show(
        &mut self,
        path: &Arc<str>,
        more: impl FnOnce(&mut Reading, &str) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(changes) = self.changes.clone() else {
            return;
        };
        if self.reading.whole(path).is_some() {
            more(&mut self.reading, path);
            self.bodies.remove(path);
            self.selecting.texts.clear();
            return cx.notify();
        }
        let (path, version) = (path.clone(), self.now.version);
        let read = self.state.read(cx).runtime.spawn({
            let path = path.clone();
            async move { changes.whole(&path).await }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(text)) = read.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // The changes may be others by now.
                if this.now.version == version {
                    this.reading.read(&path, &text);
                    more(&mut this.reading, &path);
                    this.bodies.remove(&path);
                    this.selecting.texts.clear();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The colours of a file, which are found beside the window's thread.
    fn paint(
        &mut self,
        file: &ChangedFile,
        is_dark: bool,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Paint>> {
        let whole = self.reading.whole(&file.path).cloned();
        let asked = (self.now.version, is_dark, whole.is_some());
        let own = self.paints.entry(file.path.clone()).or_default();
        if own.asked != Some(asked) {
            own.asked = Some(asked);
            let (path, file) = (file.path.clone(), file.clone());
            let found = cx
                .background_executor()
                .spawn(async move { file.paint(whole.as_deref(), is_dark) });
            cx.spawn(async move |this, cx| {
                let found = found.await;
                let _ = this.update(cx, |this, cx| {
                    let own = this.paints.get_mut(&path);
                    if let Some(own) = own.filter(|own| own.asked == Some(asked)) {
                        own.paint = Some(Arc::new(found));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        own.paint.clone()
    }

    /// Copies the selected lines, also where they are out of sight.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let files = self.now.files.clone();
        let (shown, _) = search(&files, &self.query(cx));
        let open = shown.into_iter();
        let open = open.filter(|nth| !self.reading.is_folded(&files[*nth].path));
        let open: Vec<_> = open.collect();
        let bodies = open.into_iter().map(|nth| (nth, self.body(&files[nth])));
        let bodies: Vec<_> = bodies.collect();
        let lines = bodies.iter().flat_map(|(nth, body)| {
            let rows = body.rows.iter().enumerate();
            rows.filter_map(move |(row, (_, shows))| match shows {
                Row::Line(line) => Some(((item(*nth, row), 0), &*line.text)),
                _ => None,
            })
        });
        if let Some(text) = self.selecting.texts.selected_of(lines) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    // ── The menus ──

    fn turn_menu(
        &mut self,
        which: Menu,
        entries: Vec<Entry>,
        at: At,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((open, menu)) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            if open == which {
                return;
            }
        }
        let menu = quick_menu::open(&self.state, Spot::Under(at, 4.0), MENU, entries, window, cx);
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.menu.take_if(|(_, menu)| *menu == closed);
            cx.notify();
        })
        .detach();
        self.menu = Some((which, menu));
        cx.notify();
    }

    /// What a row of a menu does with this view.
    fn act(
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = cx.weak_entity();
        move |window, cx| {
            let _ = this.update(cx, |this, cx| act(this, window, cx));
        }
    }

    fn compare_entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let base = self.base();
        let branch = self.now.branch.as_deref().unwrap_or("branch");
        let entry = |name: &'static str, scope: Scope| {
            Entry::new(
                name,
                Self::act(cx, move |this, _, cx| this.compare(scope, cx)),
            )
            .ticked(self.scope == scope)
        };
        vec![
            entry("Automatic", Scope::Auto).noted("what has changes"),
            entry("Branch changes", Scope::Branch).noted(format!("{base} → {branch}")),
            entry("Uncommitted changes", Scope::Working),
        ]
    }

    fn more_entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let diff = self.now.diff.to_string();
        let again = if self.now.is_loading {
            "Refreshing…"
        } else {
            "Refresh"
        };
        vec![
            Entry::new(
                "Expand all",
                Self::act(cx, |this, _, cx| {
                    this.reading.unfold_all();
                    cx.notify();
                }),
            ),
            Entry::new(
                "Collapse all",
                Self::act(cx, |this, _, cx| {
                    let files = this.now.files.clone();
                    this.reading.fold_all(&files);
                    cx.notify();
                }),
            ),
            Entry::Line,
            Entry::new(
                "Mark all as viewed",
                Self::act(cx, |this, _, cx| {
                    let files = this.now.files.clone();
                    for file in &*files {
                        if !this.is_viewed(&file.path) {
                            this.view(&file.path, true, cx);
                        }
                    }
                }),
            ),
            Entry::new(
                "Clear viewed",
                Self::act(cx, |this, _, cx| {
                    this.viewed.clear();
                    cx.notify();
                }),
            ),
            Entry::Line,
            Entry::new("Copy diff", move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(diff.clone()));
            }),
            Entry::new(again, Self::act(cx, |this, _, _| this.read())),
        ]
    }

    fn file_entries(&self, file: &ChangedFile, cx: &Context<Self>) -> Vec<Entry> {
        let path = file.path.clone();
        let whole = self.whole_path(&path);
        let is_there = file.status != Status::Deleted;
        let place = self.now.place.as_ref();
        let is_here = place.is_some_and(|place| place.session.is_none());
        let is_viewed = self.is_viewed(&path);
        let is_folded = self.reading.is_folded(&path);
        let mut entries = Vec::new();
        if is_there {
            let opens = path.clone();
            entries.push(Entry::new(
                "Open file",
                Self::act(cx, move |this, window, cx| this.open(&opens, window, cx)),
            ));
        }
        let copies = |text: String| {
            move |_: &mut Window, cx: &mut App| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
        };
        entries.push(Entry::new("Copy path", copies(whole.clone())));
        entries.push(Entry::new("Copy relative path", copies(path.to_string())));
        if is_there && is_here {
            entries.push(Entry::new(
                format!("Show in {FILES}"),
                Self::act(cx, move |this, _, cx| {
                    let (runtime, whole) = (&this.state.read(cx).runtime, whole.clone());
                    drop(runtime.spawn(async move { system::show_item_in_folder(whole).await }));
                }),
            ));
        }
        entries.push(Entry::Line);
        let (view, fold) = (path.clone(), path);
        entries.push(Entry::new(
            if is_viewed {
                "Mark as not viewed"
            } else {
                "Mark as viewed"
            },
            Self::act(cx, move |this, _, cx| this.view(&view, !is_viewed, cx)),
        ));
        entries.push(Entry::new(
            if is_folded { "Expand" } else { "Collapse" },
            Self::act(cx, move |this, _, cx| this.turn_file(&fold, cx)),
        ));
        entries
    }

    fn open(&self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.whole_path(path);
        open_file(&self.state, &self.session, &path, None, window, cx);
    }

    fn base(&self) -> &str {
        self.now.base.as_deref().unwrap_or("main")
    }

    // ── What it looks like ──

    fn bar(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let high = palette.high();
        let branch = self.now.branch.clone();
        let branch = branch.map(|branch| {
            let is_base = branch == self.base();
            let base = (!is_base).then(|| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .ml(px(6.0))
                    .child(div().text_color(high).child(label(self.base().to_owned())))
                    .child(icon(Icon::ArrowRight, 13.0))
            });
            let name = div()
                .id("branch")
                .min_w_0()
                .text_color(high)
                .child(label(branch.clone()).cut());
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(8.0))
                .children(base)
                .child(titled(name, branch))
        });
        let compare = button(
            "What to compare",
            Icon::ChevronDown,
            14.0,
            self.has(&Menu::Compare),
            palette,
        )
        .size(px(22.0))
        .ml(px(-4.0))
        .relative()
        .child(placed(&self.compare_at))
        .on_click(cx.listener(|this, _, window, cx| {
            let (entries, at) = (this.compare_entries(cx), this.compare_at.clone());
            this.turn_menu(Menu::Compare, entries, at, window, cx);
        }));
        let scope = self.now.shows.filter(|_| self.scope == Scope::Auto);
        let scope = scope.map(|scope| {
            let says = if scope == Scope::Working {
                "Uncommitted"
            } else {
                "Branch"
            };
            div()
                .flex_none()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(palette.fg(0.07))
                .text_size(px(11.5))
                .line_height(relative(1.5))
                .child(label(says))
        });
        let search = button(
            "Search changes",
            Icon::Search,
            15.0,
            self.is_searching,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| this.turn_search(window, cx)));
        let list = button("File list", Icon::List, 15.0, self.has_list, palette).on_click(
            cx.listener(|this, _, _, cx| {
                this.has_list = !this.has_list;
                cx.notify();
            }),
        );
        let more = button("More", Icon::Ellipsis, 15.0, self.has(&Menu::More), palette)
            .relative()
            .child(placed(&self.more_at))
            .on_click(cx.listener(|this, _, window, cx| {
                let (entries, at) = (this.more_entries(cx), this.more_at.clone());
                this.turn_menu(Menu::More, entries, at, window, cx);
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .h(px(BAR))
            .pl(px(16.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .text_size(px(13.5))
            .text_color(palette.dim())
            .child(div().flex_none().child(label(self.now.project.clone())))
            .children(branch)
            .child(titled(compare, "What to compare"))
            .children(scope)
            .child(div().flex_1())
            .child(titled(search, "Search changes"))
            .child(titled(list, "File list"))
            .child(titled(more, "More"))
    }

    fn has(&self, menu: &Menu) -> bool {
        self.menu.as_ref().is_some_and(|(open, _)| open == menu)
    }

    fn find(
        &self,
        query: &str,
        lines: usize,
        files: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = self.search.read(cx).focus_handle(cx);
        let has_keyboard = focus.is_focused(window);
        let edge = has_keyboard.then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(palette.fg(0.22))
        });
        let clear = (!query.is_empty()).then(|| {
            pressable("Clear", "Clear")
                .flex_none()
                .p(px(2.0))
                .rounded(px(4.0))
                .text_color(palette.dim())
                .child(icon(Icon::X, 12.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.search
                        .update(cx, |search, cx| search.set_value("", window, cx));
                    cx.notify();
                }))
        });
        let count = (!query.is_empty()).then(|| {
            div()
                .flex_none()
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(label(found(lines, files)))
        });
        let find = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(
                div()
                    .id("find")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(7.0))
                    .h(px(30.0))
                    .px(px(9.0))
                    .rounded(px(8.0))
                    .bg(palette.fg(0.06))
                    .cursor_text()
                    .text_size(px(13.0))
                    .text_color(palette.high())
                    // Here it is for nothing in the chat beside.
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        cx.stop_propagation();
                        if this.is_searching {
                            this.turn_search(window, cx);
                        }
                    }))
                    .on_click(move |_, window, cx| focus.focus(window, cx))
                    .children(edge)
                    .child(
                        div()
                            .flex_none()
                            .text_color(palette.dim())
                            .child(icon(Icon::Search, 13.0)),
                    )
                    .child(div().flex_1().min_w_0().child(hinted(
                        &self.search,
                        palette.dim(),
                        palette,
                        cx,
                    )))
                    .children(clear),
            )
            .children(count);
        collapse("find", self.is_searching, find, window, cx)
    }

    fn head(
        &mut self,
        file: &ChangedFile,
        query: &str,
        is_over: bool,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = ink.palette;
        let path = file.path.clone();
        let is_folded = self.reading.is_folded(&path);
        let is_viewed = self.is_viewed(&path);
        let (folder, name) = file.parts();
        let part = if is_folded { 0.0 } else { 1.0 };
        let turned = window.with_id(SharedString::from(path.to_string()), |window| {
            transition(
                "turned",
                part,
                over(Duration::from_millis(180), easing::SETTLE),
                window,
                cx,
            )
        });
        let faint = if is_viewed { 0.55 } else { 1.0 };
        let name_color = match file.status {
            Status::Added => added(palette),
            Status::Deleted => gpui::rgb(palette.pick(0xe5735f, 0xcf222e)).into(),
            Status::Renamed | Status::Modified => palette.high(),
        };
        let looks = marked(name, query, name_color, file.status == Status::Deleted);
        let name = div()
            .flex_none()
            .max_w(relative(0.6))
            .overflow_hidden()
            .opacity(faint)
            .child(crate::ui::rich::rich(looks).wrap(Wrap::Never));
        let folder = (!folder.is_empty()).then(|| {
            div()
                .min_w_0()
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(folder.to_owned()).cut())
        });
        let counts = counts(file, 6.0, palette)
            .font_family(ink.mono.clone())
            .text_size(px(12.5))
            .mr(px(4.0));
        let (views, opens, menus) = (path.clone(), path.clone(), path.clone());
        let mark = if is_viewed {
            button("Viewed", Icon::CircleCheck, 15.0, false, palette).text_color(added(palette))
        } else {
            button("Mark as viewed", Icon::Circle, 15.0, false, palette)
        };
        let mark = mark.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.view(&views, !is_viewed, cx);
        }));
        let open = (file.status != Status::Deleted).then(|| {
            let open = button("Open file", Icon::ArrowUpRight, 15.0, false, palette);
            let open = open.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open(&opens, window, cx);
            }));
            titled(open, "Open file")
        });
        let at = self.file_at.entry(path.clone()).or_default().clone();
        let menu = {
            let file = file.clone();
            let is_open = self.has(&Menu::File(path.clone()));
            button("File", Icon::Ellipsis, 15.0, is_open, palette)
                .relative()
                .child(placed(&at))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let entries = this.file_entries(&file, cx);
                    this.turn_menu(Menu::File(menus.clone()), entries, at.clone(), window, cx);
                }))
        };
        let ground = |share: f32| {
            let card = palette.theme.color.surface.card;
            mixed(card, palette.theme.color.text.primary, share)
        };
        let turns = path.clone();
        // The one that stays at the top is another than that in the list.
        let id = format!("{} {path}", if is_over { "over" } else { "head" });
        let head = pressable(SharedString::from(id), path.to_string())
            .aria_expanded(!is_folded)
            .w_full()
            .gap(px(8.0))
            .h(px(HEAD))
            .pl(px(12.0))
            .pr(px(6.0))
            .bg(ground(0.04))
            .hover(|head| head.bg(ground(0.06)))
            .text_size(px(13.5))
            .text_color(palette.dim())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(icon(Icon::ChevronRight, 14.0).turned(90.0 * turned))
            .child(
                div()
                    .flex_none()
                    .opacity(faint)
                    .child(icon(icon_for(&path), 14.0)),
            )
            .child(name)
            .children(folder)
            .child(div().flex_1())
            .child(counts)
            .child(titled(
                mark,
                if is_viewed {
                    "Viewed"
                } else {
                    "Mark as viewed"
                },
            ))
            .children(open)
            .child(titled(menu, "File"))
            .on_click(cx.listener(move |this, _, _, cx| this.turn_file(&turns, cx)));
        ringed(head, "head ring", 0.0, window, cx)
    }

    /// One of the rows of a file.
    #[expect(clippy::too_many_arguments, reason = "all of it is what a row shows")]
    fn row(
        &self,
        file: &ChangedFile,
        nth: usize,
        row: &Row,
        paint: Option<&Paint>,
        query: &str,
        sideways: f32,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ink.palette;
        let wide = |id: String, says: &str| {
            pressable(SharedString::from(id), says.to_owned())
                .w_full()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(12.0))
                .font_family(crate::assets::FAMILY)
                .text_size(px(13.0))
                .text_color(palette.dim())
                .hover(|wide| wide.text_color(palette.high()).bg(palette.fg(0.04)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        match row {
            Row::Note(says) => div()
                .px(px(16.0))
                .py(px(10.0))
                .font_family(crate::assets::FAMILY)
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(*says))
                .into_any_element(),
            Row::Gap {
                hunk,
                count,
                context,
            } => {
                let (path, hunk) = (file.path.clone(), *hunk);
                let context = (!context.is_empty()).then(|| {
                    div()
                        .min_w_0()
                        .font_family(ink.mono.clone())
                        .text_size(px(12.5))
                        .text_color(palette.med())
                        .child(label(context.to_string()).cut())
                });
                let gap = wide(format!("gap {hunk}"), "Show these lines")
                    .child(icon(Icon::ChevronUp, 13.0))
                    .child(div().flex_none().child(label(unmodified(*count))))
                    .children(context)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show(&path, move |reading, path| reading.open(path, hunk), cx);
                    }));
                div()
                    .py(px(4.0))
                    .child(titled(gap, "Show these lines"))
                    .into_any_element()
            }
            Row::More => {
                let path = file.path.clone();
                let more = wide("more".to_owned(), "Show more lines")
                    .child(icon(Icon::ChevronDown, 13.0))
                    .child(label("Show more lines"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show(&path, |reading, path| reading.show_more(path), cx);
                    }));
                div().pt(px(6.0)).child(more).into_any_element()
            }
            Row::Line(line) => {
                Self::line(nth, line, paint, query, sideways, ink).into_any_element()
            }
        }
    }

    fn line(
        nth: usize,
        line: &Line,
        paint: Option<&Paint>,
        query: &str,
        sideways: f32,
        ink: &Ink,
    ) -> Div {
        let palette = ink.palette;
        let wash = match line.kind {
            Kind::Added => Some((
                gpui::rgba(palette.pick(0x2ea0_4326, 0x1a7f_371a)),
                gpui::rgb(palette.pick(0x3fb950, 0x1a7f37)),
            )),
            Kind::Removed => Some((
                gpui::rgba(palette.pick(0xf851_4921, 0xcf22_2e14)),
                gpui::rgb(palette.pick(0xf85149, 0xcf222e)),
            )),
            Kind::Same => None,
        };
        let number = |number: Option<usize>| {
            let number = number.map(|number| label(number.to_string()).tabular());
            div()
                .flex()
                .flex_none()
                .justify_end()
                .w(px(NUMBER))
                .pr(px(10.0))
                .text_color(if wash.is_some() {
                    palette.dim()
                } else {
                    palette.ghost()
                })
                .children(number)
        };
        let parts = if query.is_empty() {
            painted(
                &line.text,
                paint.map_or(&[], |paint| paint.of(line)),
                palette,
            )
        } else {
            marked(&line.text, query, palette.high(), false)
        };
        let ink = ink.of_item(nth, None);
        let text = ink.text(parts, false).wrap(Wrap::Never);
        let edge = wash.map(|(_, edge)| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.0))
                .bg(edge)
        });
        div()
            .relative()
            .w_full()
            .h(px(LINE))
            .overflow_hidden()
            .when_some(wash, |row, (wash, _)| row.bg(wash))
            .child(
                div()
                    .absolute()
                    .left(px(-sideways))
                    .top_0()
                    .flex()
                    .children(edge)
                    .child(number(line.old))
                    .child(number(line.new))
                    .child(div().flex_none().pl(px(BEFORE)).pr(px(AFTER)).child(text)),
            )
    }

    /// The changed files beside the lines.
    fn list(
        &self,
        shown: &[usize],
        lit: Option<usize>,
        tops: &[f32],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let files = self.now.files.clone();
        let rows = shown.iter().enumerate().map(|(nth, file)| {
            let file = &files[*file];
            let (folder, name) = file.parts();
            let color = match file.status {
                Status::Added => added(palette),
                Status::Deleted => gpui::rgb(0x00e5_735f).into(),
                Status::Renamed | Status::Modified => palette.high(),
            };
            let (path, top) = (file.path.clone(), tops[nth]);
            let row = pressable(SharedString::from(format!("row {path}")), path.to_string())
                .w_full()
                .flex_none()
                .gap(px(8.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .text_size(px(13.0))
                .when(lit == Some(nth), |row| row.bg(palette.fg(0.09)))
                .when(lit != Some(nth), |row| {
                    row.hover(|row| row.bg(palette.fg(0.06)))
                })
                .when(self.is_viewed(&path), |row| row.opacity(0.6))
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.dim())
                        .child(icon(icon_for(&path), 14.0)),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(relative(0.6))
                        .text_color(color)
                        .child(label(name.to_owned()).cut()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(palette.dim())
                        .child(label(folder.to_owned()).cut()),
                )
                .child(counts(file, 4.0, palette).text_size(px(12.0)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reading.fold(&path, false);
                    this.scroll.go_to(top);
                    cx.notify();
                }));
            titled(row, file.path.to_string())
        });
        let area = self
            .list_scroll
            .area("files", window, cx)
            .child(div().flex().flex_col().p(px(6.0)).children(rows));
        self.list_scroll
            .with_thumb("files", area, palette)
            .flex_none()
            .w(px(LIST))
            .h_full()
            .border_l_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .with_animation(
                "in",
                Animation::new(LIST_COMES).with_easing(curve(easing::ARRIVE)),
                |list, time| list.opacity(time).left(px(16.0 * (1.0 - time))),
            )
    }

    /// Says why there is nothing to look at.
    fn nothing(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(why) = self.now.trouble.as_ref().filter(|_| !self.now.is_loading) {
            if why.to_lowercase().contains("not a git repository") {
                let text = "This folder isn't tracked by git, so there's nothing to compare. Run \
                            git init in it to see changes here.";
                let nothing = empty(Icon::GitBranch, "Not a git repository", text, palette);
                return Some(nothing.into_any_element());
            }
            let again = small_button("Try again", "Try again", false, palette)
                .on_click(cx.listener(|this, _, _, _| this.read()));
            let nothing = empty(Icon::CircleAlert, "Diff failed", why, palette);
            let nothing = nothing.child(div().mt(px(8.0)).child(again));
            return Some(nothing.into_any_element());
        }
        if !self.now.files.is_empty() {
            return None;
        }
        if self.now.is_loading {
            let reads = div()
                .p(px(24.0))
                .text_size(px(13.0))
                .text_color(palette.dim())
                .child(label("Reading the changes…"));
            return Some(reads.into_any_element());
        }
        let text = if self.scope == Scope::Working {
            "Nothing uncommitted in this folder.".to_owned()
        } else {
            format!("Nothing ahead of {} and nothing uncommitted.", self.base())
        };
        Some(empty(Icon::CircleCheck, "No changes", &text, palette).into_any_element())
    }

    /// The files with their lines: those that are in sight.
    fn files(
        &mut self,
        shown: &[usize],
        query: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<f32>, Option<usize>) {
        let files = self.now.files.clone();
        let list = if self.has_list { LIST } else { 0.0 };
        let width = self.width - list;
        let mono = mono(cx);
        let ink = Ink::new(
            palette,
            mono.clone(),
            self.selecting.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            self.session.as_str().into(),
            width,
        );
        let letter = width_of("0", gpui::font(mono.clone()), LETTERS, window);
        // Where each file begins, how high its lines are and how much of that shows.
        let mut places = Vec::with_capacity(shown.len());
        let mut at = 0.0;
        for nth in shown {
            let file = &files[*nth];
            let body = self.body(file);
            let part = if self.reading.is_folded(&file.path) {
                0.0
            } else {
                1.0
            };
            let id = SharedString::from(format!("fold {}", file.path));
            let part = window.with_id(id, |window| {
                transition("height", part, over(FOLDS, easing::SNAP), window, cx)
            });
            let height = body.height * part;
            places.push((at, height, body));
            // With the line under it.
            at += HEAD + height + 1.0;
        }
        let left = left_out(self.now.left_out);
        let whole = at + left.as_ref().map_or(0.0, |_| 68.0);
        let (page, _, above) = self.scroll.place();
        let page = f32::from(page).max(f32::from(window.viewport_size().height) / 2.0);
        let above = f32::from(above);
        let (start, end) = (above - BEYOND, above + page + BEYOND);
        let line = hsla(palette.theme.color.border.subtle);
        let mut content = div()
            .relative()
            .w_full()
            .h(px(whole))
            .font_family(mono)
            .text_size(px(LETTERS))
            .line_height(px(LINE));
        for (nth, (top, height, body)) in shown.iter().zip(&places) {
            let bottom = top + HEAD + height + 1.0;
            if bottom < start || *top > end {
                continue;
            }
            let file = files[*nth].clone();
            let paint = if *height > 0.0 && query.is_empty() {
                self.paint(&file, palette.dark, cx)
            } else {
                None
            };
            let widest = body.widest as f32 * letter + 2.0 * NUMBER + BEFORE + AFTER;
            let most = (widest - width).max(0.0);
            let sideways = self.sideways.get(&file.path).copied().unwrap_or(0.0);
            let sideways = sideways.min(most);
            let from = body
                .rows
                .partition_point(|(at, _)| top + HEAD + at + 42.0 < start);
            let mut lines = div()
                .id(SharedString::from(format!("lines {}", file.path)))
                .relative()
                .w_full()
                .h(px(*height))
                .opacity((*height / body.height).min(1.0))
                .overflow_hidden();
            for (row, (at, shows)) in body.rows.iter().enumerate().skip(from) {
                if top + HEAD + at > end || at > height {
                    break;
                }
                let item = item(*nth, row);
                let shows = self.row(
                    &file,
                    item,
                    shows,
                    paint.as_deref(),
                    query,
                    sideways,
                    &ink,
                    cx,
                );
                lines = lines.child(div().absolute().top(px(*at)).left_0().w_full().child(shows));
            }
            let path = file.path.clone();
            let held = self
                .held
                .borrow_mut()
                .entry(path.clone())
                .or_default()
                .clone();
            let thumb = {
                let (this, path) = (cx.entity(), path.clone());
                let to = move |before: Pixels, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        this.sideways.insert(path.clone(), f32::from(before));
                        cx.notify();
                    });
                };
                let (page, more, before) = (px(width), px(most), px(sideways));
                wide_thumb(SIDEWAYS, page, more, before, &held, palette, to)
            };
            let lines = lines.group(SIDEWAYS).children(thumb);
            let lines =
                lines.on_scroll(cx.listener(move |this, event: &gpui::ScrollEvent, _, cx| {
                    let by = f32::from(event.delta.pixel_delta(px(LINE)).x);
                    if by != 0.0 && most > 0.0 {
                        let now = this.sideways.entry(path.clone()).or_default();
                        *now = (now.min(most) - by).clamp(0.0, most);
                        cx.notify();
                    }
                }));
            let head = self.head(&file, query, false, &ink, window, cx);
            content = content.child(
                div()
                    .absolute()
                    .top(px(*top))
                    .left_0()
                    .w_full()
                    .border_b_1()
                    .border_color(line)
                    .child(head.font_family(crate::assets::FAMILY))
                    .child(lines),
            );
        }
        let content = content.children(left.map(|says| {
            div()
                .absolute()
                .top(px(at))
                .left_0()
                .p(px(24.0))
                .font_family(crate::assets::FAMILY)
                .text_size(px(13.0))
                .text_color(palette.dim())
                .child(label(says))
        }));
        let tops: Vec<f32> = places.iter().map(|(top, ..)| *top).collect();
        // The file at the top, whose head stays there until the next one comes.
        let first = tops
            .partition_point(|top| *top <= above + 0.5)
            .checked_sub(1);
        let over = first.filter(|first| {
            let (top, height, _) = &places[*first];
            above > top + 0.5 && above < top + HEAD + height
        });
        let over = over.map(|first| {
            let (top, height, _) = &places[first];
            let room = top + HEAD + height + 1.0 - above;
            let file = files[shown[first]].clone();
            let head = self.head(&file, query, true, &ink, window, cx);
            div()
                .absolute()
                .top(px((room - HEAD).min(0.0)))
                .left_0()
                .w_full()
                .child(head)
        });
        let lit = tops
            .partition_point(|top| *top <= above + 8.0)
            .checked_sub(1);
        let area = self.scroll.area("changes", window, cx).child(content);
        let area = self
            .scroll
            .with_thumb("changes", area, palette)
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .children(over);
        let area = area.capture_action(cx.listener(|this, _: &CopySelection, _, cx| {
            cx.stop_propagation();
            this.copy(cx);
        }));
        let area = self
            .selecting
            .in_area(area, |this: &mut Self| &mut this.selecting, cx);
        (area, tops, lit)
    }
}

/// A square button of the view, 26 px high.
fn button(
    name: &'static str,
    which: Icon,
    size: f32,
    is_on: bool,
    palette: Palette,
) -> Stateful<Div> {
    pressable(name, name)
        .flex_none()
        .justify_center()
        .size(px(26.0))
        .rounded(px(7.0))
        .text_color(if is_on { palette.high() } else { palette.dim() })
        .when(is_on, |button| button.bg(palette.fg(0.08)))
        .hover(|button| button.bg(palette.fg(0.08)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(which, size))
}

/// The colour of what is new.
fn added(palette: Palette) -> Hsla {
    gpui::rgb(palette.pick(0x3fb950, 0x1a7f37)).into()
}

fn counts(file: &ChangedFile, gap: f32, palette: Palette) -> Div {
    let gone: Hsla = gpui::rgb(palette.pick(0xe5735f, 0xcf222e)).into();
    let count = |sign: &str, count: usize, color: Hsla| {
        let says = format!("{sign}{}", counted(count));
        (count > 0).then(|| div().text_color(color).child(label(says).tabular()))
    };
    div()
        .flex()
        .flex_none()
        .gap(px(gap))
        .children(count("+", file.added, added(palette)))
        .children(count("−", file.removed, gone))
}

fn icon_for(path: &str) -> Icon {
    match look_of(path) {
        FileLook::Note => Icon::StickyNote,
        FileLook::Page => Icon::Globe,
        FileLook::Picture => Icon::Picture,
        FileLook::Code => Icon::CodeXml,
        FileLook::Settings => Icon::File,
        FileLook::Text => Icon::FileText,
    }
}

type Parts = Vec<(SharedString, Look)>;

fn plain(color: Hsla) -> Look {
    Look {
        color: Some(color),
        ..Look::default()
    }
}

/// `text` in its colours, as far as they are known.
fn painted(text: &str, stretches: &[fleetify_content::code::Stretch], palette: Palette) -> Parts {
    let mut parts = Parts::new();
    let mut start = 0;
    for stretch in stretches {
        let Some(part) = text.get(start..stretch.end) else {
            break;
        };
        start = stretch.end;
        let look = Look {
            weight: stretch.is_bold.then_some(FontWeight::BOLD),
            italic: stretch.is_italic,
            underlined: stretch.is_underlined,
            struck: stretch.is_struck,
            ..plain(gpui::rgb(stretch.color).into())
        };
        parts.push((part.to_owned().into(), look));
    }
    if start < text.len() || parts.is_empty() {
        parts.push((text[start..].to_owned().into(), plain(palette.high())));
    }
    parts
}

/// `text` with what is searched for marked in it.
fn marked(text: &str, query: &str, color: Hsla, struck: bool) -> Parts {
    let look = Look {
        struck,
        ..plain(color)
    };
    let mark = Look {
        framed: Some(Frame {
            background: Hsla::from(gpui::rgb(0x00d2_9922)).opacity(0.4),
            border: None,
            radius: 2.0,
            beside: 0.0,
            above: 0.0,
        }),
        ..look.clone()
    };
    let mut parts = Parts::new();
    let mut at = 0;
    for (start, end) in marks(text, query) {
        if start > at {
            parts.push((text[at..start].to_owned().into(), look.clone()));
        }
        parts.push((text[start..end].to_owned().into(), mark.clone()));
        at = end;
    }
    if at < text.len() || parts.is_empty() {
        parts.push((text[at..].to_owned().into(), look));
    }
    parts
}

/// Reads the changes again once the agent's turn is over.
async fn follow_chat(
    chat: ChatTranscriptVm,
    this: gpui::WeakEntity<ChangesView>,
    cx: &mut gpui::AsyncApp,
) {
    loop {
        let mut changes = chat.transcript().subscribe();
        loop {
            let Some(update) = changes.next().await else {
                return;
            };
            let kept = this.update(cx, |this, _| {
                let was_running = this.chat.snapshot.turn.running;
                let kept = this.chat.update(update);
                if was_running && !this.chat.snapshot.turn.running {
                    this.read();
                }
                kept
            });
            match kept {
                Ok(Ok(())) => {}
                // An update was missed: a new subscription starts from the whole.
                Ok(Err(_)) => break,
                Err(_) => return,
            }
        }
    }
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selecting.texts.begin();
        let palette = palette(window, cx);
        let measured = measured(cx.weak_entity(), |this: &mut Self| &mut this.width);
        if self.now.place.is_none() {
            let text = "Open a session to see what it changed.";
            let nothing = empty(Icon::GitBranch, "No active project", text, palette);
            return div().size_full().child(nothing);
        }
        let query = self.query(cx);
        let (shown, lines) = search(&self.now.files, &query);
        let bar = self.bar(palette, cx);
        let find = self.find(&query, lines, shown.len(), palette, window, cx);
        let page = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(measured)
            .child(bar)
            .child(find);
        if let Some(nothing) = self.nothing(palette, cx) {
            return page.child(div().flex_1().min_h_0().child(nothing));
        }
        if self.width <= 0.0 {
            return page;
        }
        if shown.is_empty() {
            let text = format!("Nothing in the changes reads “{query}”.");
            let nothing = empty(Icon::Search, "No match", &text, palette);
            return page.child(div().flex_1().min_h_0().child(nothing));
        }
        let (files, tops, lit) = self.files(&shown, &query, palette, window, cx);
        let list = self
            .has_list
            .then(|| self.list(&shown, lit, &tops, palette, window, cx));
        page.child(div().flex().flex_1().min_h_0().child(files).children(list))
    }
}
