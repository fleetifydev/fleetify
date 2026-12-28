//! The files of a session's folder: the one that shows, and beside it the tree
//! (`workspace/panes/files-view.tsx`).

mod dialogs;
mod find;
mod text;
mod tree;

use std::sync::Arc;
use std::time::Duration;

use fleetify_host::session_files::{Files, SessionFiles};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::files::{
    cant_show, crumbs, is_markdown, FilesSettings, TreePlace, NARROWEST, WIDEST,
};
use fleetify_viewmodel::workspace::View;
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, BoxShadow, ClipboardItem, Context, Div,
    Entity, FocusHandle, Focusable as _, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{EditorState, InputEvent, InputState};

use self::find::Find;
use self::text::Written;
use super::quick_menu::{self, placed, At, Entry, QuickMenu, Spot};
use super::selecting::Selecting;
use super::tasks::measured;
use super::{empty, icon_of};
use crate::assets::Icon;
use crate::sidebar::menus::FILES as MANAGER;
use crate::state::AppState;
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const BAR: f32 = 38.0;
/// How wide the bar's menu is, and that of what is in the tree.
const MENU: f32 = 250.0;
const TREE_MENU: f32 = 220.0;

pub struct FilesView {
    state: Entity<AppState>,
    session: String,
    /// None beside a session that isn't started yet.
    files: Option<SessionFiles>,
    now: Arc<Files>,
    settings: FilesSettings,
    filter: Entity<InputState>,
    /// The file as text.
    written: Written,
    find: Find,
    /// The path of the Markdown file whose page doesn't show, but its text.
    as_text: Option<String>,
    page: Page,
    menu: Option<Entity<QuickMenu>>,
    /// Whether that is the bar's.
    is_bar_menu: bool,
    more_at: At,
    tree: tree::Tree,
    /// Where the line beside the tree was taken, and how wide the tree was.
    pulled: Option<(Pixels, f32)>,
    /// How wide all of it is.
    width: f32,
    focus: FocusHandle,
    _follows: Option<Task<()>>,
}

/// The page of a Markdown file.
struct Page {
    selecting: Selecting,
    kept: std::rc::Rc<crate::chat::ink::Kept>,
    scroll: SmoothScroll,
}

impl FilesView {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let own = state.read(cx);
        let settings = own.remembered.get().files;
        let files = (session != draft::ID).then(|| own.files.of(session));
        let filter = field("Filter, or ? to search", window, cx);
        cx.subscribe(&filter, |this: &mut Self, filter, event, cx| {
            if matches!(event, InputEvent::Change) {
                let typed = filter.read(cx).value();
                if let Some(files) = &this.files {
                    files.search(&typed);
                }
                this.tree.start_over();
            }
        })
        .detach();
        let mut this = Self {
            state,
            session: session.to_owned(),
            files,
            now: Arc::default(),
            settings,
            filter,
            written: Written::new(settings, window, cx),
            find: Find::new(window, cx),
            as_text: None,
            page: Page {
                selecting: Selecting::new(cx),
                kept: std::rc::Rc::default(),
                scroll: SmoothScroll::default(),
            },
            menu: None,
            is_bar_menu: false,
            more_at: At::default(),
            tree: tree::Tree::new(cx),
            pulled: None,
            width: 0.0,
            focus: cx.focus_handle(),
            _follows: None,
        };
        this.turn(true, window, cx);
        this
    }

    /// The files are followed while they show, and only then.
    pub fn turn(&mut self, shows: bool, window: &mut Window, cx: &mut Context<Self>) {
        let watched = self.files.as_ref().filter(|_| shows);
        let Some(mut watched) = watched.map(SessionFiles::watch) else {
            return self.rest();
        };
        let now = watched.borrow_and_update().clone();
        self._follows = Some(cx.spawn_in(window, async move |this, cx| {
            while watched.changed().await.is_ok() {
                let now = watched.borrow_and_update().clone();
                let told = this.update_in(cx, |this: &mut Self, window, cx| {
                    this.hear(now, window, cx);
                });
                if told.is_err() {
                    return;
                }
            }
        }));
        self.hear(now, window, cx);
    }

    /// Nobody sees them: they aren't followed until they show again.
    pub fn rest(&mut self) {
        self._follows = None;
    }

    fn hear(&mut self, now: Arc<Files>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.now.file.as_ref();
        let is_other = before.map(|file| &file.path) != now.file.as_ref().map(|file| &file.path);
        let was_asked = before.and_then(|file| file.line);
        if is_other {
            self.find.is_open = false;
            self.written
                .editor()
                .update(cx, |editor, cx| editor.close_search(cx));
            self.page.scroll.reset();
            self.page.selecting.texts.clear();
        }
        // The field may be emptied, as when the session's folder is another.
        if now.query != self.now.query && *self.filter.read(cx).value() != *now.query {
            let query = now.query.clone();
            self.filter
                .update(cx, |filter, cx| filter.set_value(query, window, cx));
        }
        self.now = now;
        self.tree.lay(&self.now);
        if let Some(file) = self.now.file.clone() {
            if is_other {
                self.tree.look_for(&file.path);
            }
            self.written.show(&file, self.settings, window, cx);
            if let Some((line, _)) = file.line.filter(|_| was_asked != file.line || is_other) {
                self.as_text = Some(file.path);
                self.written.go_to(line, window, cx);
            }
        }
        cx.notify();
    }

    fn set(&mut self, change: impl Fn(&mut FilesSettings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| change(&mut kept.files));
        cx.notify();
    }

    /// The name of the file that shows.
    pub fn file_name(&self) -> Option<SharedString> {
        let file = self.now.file.as_ref()?;
        let name = file.path.rsplit(['/', '\\']).next()?;
        Some(name.to_owned().into())
    }

    fn root(&self) -> &str {
        self.now.root.as_ref().map_or("", |root| &root.folder)
    }

    /// Whether the folder is on this machine.
    fn is_here(&self) -> bool {
        self.now
            .root
            .as_ref()
            .is_some_and(|root| root.session.is_none())
    }

    fn copy(text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    fn reveal(&self, path: String, cx: &mut Context<Self>) {
        let runtime = &self.state.read(cx).runtime;
        drop(
            runtime.spawn(async move { fleetify_desktop::system::show_item_in_folder(path).await }),
        );
    }

    /// Gives the keyboard to the field over the tree.
    fn go_to_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings.has_tree {
            self.set(|settings| settings.has_tree = true, cx);
        }
        let filter = self.filter.clone();
        window.on_next_frame(move |window, cx| {
            filter.read(cx).focus_handle(cx).focus(window, cx);
            filter.update(cx, |filter, cx| filter.select_all(window, cx));
        });
    }

    fn save(&self) {
        if let Some(files) = &self.files {
            files.save();
        }
    }

    // ── The menus ──

    fn act(
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut gpui::App) + 'static {
        let this = cx.weak_entity();
        move |window, cx| {
            let _ = this.update(cx, |this, cx| act(this, window, cx));
        }
    }

    fn open_menu(
        &mut self,
        spot: Spot,
        width: f32,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_bar_menu = matches!(spot, Spot::Under(..));
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
            if is_bar_menu && self.is_bar_menu {
                return;
            }
        }
        let menu = quick_menu::open(&self.state, spot, width, entries, window, cx);
        cx.subscribe(&menu, |this, closed, _: &gpui::DismissEvent, cx| {
            this.menu.take_if(|menu| *menu == closed);
            cx.notify();
        })
        .detach();
        self.menu = Some(menu);
        self.is_bar_menu = is_bar_menu;
        cx.notify();
    }

    fn bar_entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let settings = self.settings;
        let root = self.root().to_owned();
        let has_root = self.now.root.is_some();
        let place = |name: &'static str, place: TreePlace| {
            let put = Self::act(cx, move |this, _, cx| {
                this.set(
                    |settings| {
                        settings.place = place;
                        settings.has_tree = true;
                    },
                    cx,
                );
            });
            Entry::new(name, put).ticked(settings.place == place)
        };
        let note = match settings.place {
            TreePlace::Auto => "Automatic",
            TreePlace::Left => "Left",
            TreePlace::Right => "Right",
        };
        let keys = if cfg!(target_os = "macos") {
            "⌘P"
        } else {
            "Ctrl+P"
        };
        let filter = Self::act(cx, |this, window, cx| this.go_to_filter(window, cx));
        let mut entries = vec![Entry::new("Go to file or search", filter).keyed(keys)];
        if has_root {
            for (name, is_folder) in [("New file…", false), ("New folder…", true)] {
                let root = root.clone();
                let make = Self::act(cx, move |this, window, cx| {
                    this.ask_to_create(&root, is_folder, window, cx);
                });
                entries.push(Entry::new(name, make));
            }
        }
        let turn = Self::act(cx, |this, _, cx| {
            this.set(|settings| settings.has_tree = !settings.has_tree, cx);
        });
        let fold = Self::act(cx, |this, _, _| {
            if let Some(files) = &this.files {
                files.fold_all();
            }
        });
        let places = vec![
            place("Automatic", TreePlace::Auto),
            place("Left", TreePlace::Left),
            place("Right", TreePlace::Right),
        ];
        let wrap = Self::act(cx, |this, window, cx| {
            this.set(|settings| settings.wraps = !settings.wraps, cx);
            this.written.set(this.settings, window, cx);
        });
        let saves = Self::act(cx, |this, _, cx| {
            this.set(
                |settings| settings.saves_itself = !settings.saves_itself,
                cx,
            );
            if let Some(files) = &this.files {
                files.set_saves_itself(this.settings.saves_itself);
            }
        });
        let tabs = [2, 4, 8].map(|tab| {
            let set = Self::act(cx, move |this, window, cx| {
                this.set(|settings| settings.tab = tab, cx);
                this.written.set(this.settings, window, cx);
            });
            Entry::new(format!("{tab} spaces"), set).ticked(settings.tab == tab)
        });
        entries.extend([
            Entry::Line,
            Entry::new("Show file tree", turn).ticked(settings.has_tree),
            Entry::page("File tree position", places).noted(note),
            Entry::Line,
            Entry::new("Collapse all folders", fold).disabled(!self.now.is_any_open),
            Entry::Line,
            Entry::new("Word wrap", wrap).ticked(settings.wraps),
            Entry::new("Auto save", saves).ticked(settings.saves_itself),
            Entry::page("Tab size", tabs.into()).noted(settings.tab.to_string()),
            Entry::page("More settings", self.file_entries(cx)),
        ]);
        entries
    }

    fn file_entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let file = self.now.file.as_ref();
        let path = file.map(|file| file.path.clone());
        let relative = file.map(|file| file.relative.clone()).unwrap_or_default();
        let shows = path.clone().unwrap_or_else(|| self.root().to_owned());
        let (none, whole) = (path.is_none(), path.unwrap_or_default());
        let is_mac = cfg!(target_os = "macos");
        let keys = |mac: &'static str, other: &'static str| if is_mac { mac } else { other };
        vec![
            Entry::new("Save now", Self::act(cx, |this, _, _| this.save()))
                .keyed(keys("⌘S", "Ctrl+S"))
                .disabled(!file.is_some_and(|file| file.is_unsaved)),
            Entry::new(
                "Find in file",
                Self::act(cx, |this, window, cx| this.find(window, cx)),
            )
            .keyed(keys("⌘F", "Ctrl+F"))
            .disabled(none || self.shows_page()),
            Entry::Line,
            Entry::new(
                "Copy path",
                Self::act(cx, move |_, _, cx| Self::copy(&whole, cx)),
            )
            .disabled(none),
            Entry::new(
                "Copy relative path",
                Self::act(cx, move |_, _, cx| Self::copy(&relative, cx)),
            )
            .disabled(none),
            Entry::new(
                format!("Show in {MANAGER}"),
                Self::act(cx, move |this, _, cx| this.reveal(shows.clone(), cx)),
            )
            .disabled(!self.is_here()),
            Entry::Line,
            Entry::new(
                "Close file",
                Self::act(cx, |this, _, _| {
                    if let Some(files) = &this.files {
                        files.close_file();
                    }
                }),
            )
            .disabled(none),
        ]
    }

    // ── What it looks like ──

    /// Whether the page of the file shows, and not its text.
    fn shows_page(&self) -> bool {
        let file = self.now.file.as_ref();
        file.is_some_and(|file| {
            is_markdown(&file.path) && self.as_text.as_ref() != Some(&file.path)
        })
    }

    fn bar(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let file = self.now.file.as_ref();
        let parts = file.map_or_else(Vec::new, |file| crumbs(self.root(), &file.path));
        let last = parts.len().saturating_sub(1);
        let names = parts.into_iter().enumerate().map(|(nth, crumb)| {
            if nth == last {
                return div()
                    .flex_none()
                    .max_w_full()
                    .px(px(3.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(crumb.name).cut())
                    .into_any_element();
            }
            let folder = crumb.folder;
            let name = SharedString::from(format!("crumb {nth}"));
            let shown = pressable(name, crumb.name.clone())
                .min_w_0()
                .px(px(3.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .child(label(crumb.name).cut())
                .when(folder.is_some(), |crumb| {
                    crumb.hover(|crumb| crumb.text_color(palette.high()).bg(palette.fg(0.06)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let (Some(files), Some(folder)) = (&this.files, &folder) {
                        files.fold(folder, false);
                        if !this.settings.has_tree {
                            this.set(|settings| settings.has_tree = true, cx);
                        }
                    }
                }));
            div()
                .flex()
                .min_w_0()
                .items_center()
                .child(titled(shown, "Show in the tree"))
                .child(
                    div()
                        .flex_none()
                        .px(px(1.0))
                        .text_color(palette.ghost())
                        .child(label("/")),
                )
                .into_any_element()
        });
        let names = div()
            .id("crumbs")
            .flex()
            .min_w_0()
            .items_center()
            .overflow_hidden()
            .text_size(px(13.5))
            .text_color(palette.dim())
            .children(names);
        let names = match file {
            Some(file) => titled(names, file.path.clone()).into_any_element(),
            None => names.into_any_element(),
        };
        let dot = file.filter(|file| file.is_unsaved).map(|_| {
            let dot = div()
                .id("unsaved")
                .flex_none()
                .size(px(7.0))
                .ml(px(-2.0))
                .rounded_full()
                .bg(palette.high())
                .opacity(0.7);
            titled(dot, "Unsaved changes")
        });
        let page = file.filter(|file| is_markdown(&file.path)).map(|file| {
            let (path, shows) = (file.path.clone(), self.shows_page());
            let (name, which) = if shows {
                ("Edit source", Icon::CodeXml)
            } else {
                ("Show the page", Icon::Eye)
            };
            let turn = button(name, which, false, false, palette);
            titled(
                turn.on_click(cx.listener(move |this, _, _, cx| {
                    this.as_text = shows.then(|| path.clone());
                    cx.notify();
                })),
                name,
            )
        });
        let has_tree = self.settings.has_tree;
        let can_fold = self.now.is_any_open && has_tree;
        let fold = button(
            "Collapse all folders",
            Icon::FoldVertical,
            false,
            !can_fold,
            palette,
        );
        let fold = fold.when(can_fold, |fold| {
            fold.on_click(cx.listener(|this, _, _, _| {
                if let Some(files) = &this.files {
                    files.fold_all();
                }
            }))
        });
        let name = if has_tree {
            "Hide file tree"
        } else {
            "Show file tree"
        };
        let list = button(name, Icon::List, has_tree, false, palette).on_click(cx.listener(
            |this, _, _, cx| {
                this.set(|settings| settings.has_tree = !settings.has_tree, cx);
            },
        ));
        let is_open = self.menu.is_some() && self.is_bar_menu;
        let more = button("More", Icon::Ellipsis, is_open, false, palette)
            .relative()
            .child(placed(&self.more_at))
            .on_click(cx.listener(|this, _, window, cx| {
                let (entries, at) = (this.bar_entries(cx), this.more_at.clone());
                this.open_menu(Spot::Under(at, 6.0), MENU, entries, window, cx);
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .h(px(BAR))
            .pl(px(14.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(names)
            .children(dot)
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.0))
                    .children(page)
                    .child(titled(fold, "Collapse all folders"))
                    .child(titled(list, name))
                    .child(titled(more, "More")),
            )
    }

    /// The file, or why none shows.
    fn file(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let says = |which: Option<Icon>, title: &'static str, text: String| {
            div()
                .flex()
                .flex_col()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .p(px(24.0))
                .children(which.map(|which| {
                    div()
                        .mb(px(6.0))
                        .text_color(palette.dim())
                        .child(icon(which, 22.0).stroke(1.5))
                }))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.high())
                        .child(label(title)),
                )
                .child(
                    div()
                        .max_w(px(280.0))
                        .text_center()
                        .text_size(px(13.0))
                        .line_height(relative(1.45))
                        .text_color(palette.dim())
                        .child(SharedString::from(text)),
                )
                .into_any_element()
        };
        let Some(file) = &self.now.file else {
            let text = "Pick a file in the tree, or click a file path in the conversation.";
            return says(
                Some(Icon::Folder),
                "Open files appear here",
                text.to_owned(),
            );
        };
        if let Some(why) = &file.trouble {
            return says(None, "Can’t show this file", cant_show(why));
        }
        if file.text.is_none() {
            return loading(palette).into_any_element();
        }
        if self.shows_page() {
            return self.markdown(file, palette, window, cx).into_any_element();
        }
        self.written
            .element(self.settings, palette, window, cx)
            .into_any_element()
    }

    /// Says that what was written couldn't be saved, and that it isn't lost.
    fn save_trouble(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let file = self.now.file.as_ref()?;
        let (why, is_conflict) = (file.save_trouble.as_ref()?, file.is_conflict);
        let act = |name: &'static str| {
            pressable(name, name)
                .flex_none()
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(palette.theme.color.border.strong))
                .text_color(palette.med())
                .font_weight(FontWeight::MEDIUM)
                .child(label(name))
        };
        let again = act(if is_conflict {
            "Save mine"
        } else {
            "Try again"
        })
        .on_click(cx.listener(|this, _, _, _| this.save()));
        let other = is_conflict.then(|| {
            act("Take the new one").on_click(cx.listener(|this, _, _, _| {
                if let Some(files) = &this.files {
                    files.discard();
                }
            }))
        });
        let (why, under) = if is_conflict {
            (why.clone(), "Yours isn't saved yet. Which one stays?")
        } else {
            (format!("Couldn't save: {why}"), "Your edits are kept.")
        };
        let says = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_color(palette.med())
                    .child(SharedString::from(why)),
            )
            .child(SharedString::from(under));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(6.0))
                .px(px(12.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(hsla(palette.theme.color.border.subtle))
                .bg(palette.fg(0.03))
                .text_size(px(11.5))
                .text_color(palette.dim())
                .child(says)
                .child(div().flex().gap(px(8.0)).child(again).children(other)),
        )
    }

    /// The line beside the tree, which makes it wider.
    fn edge(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let line = hsla(palette.theme.color.border.subtle);
        let lit = palette.fg(0.22);
        div()
            .id("tree edge")
            .group("tree edge")
            .relative()
            .flex_none()
            .w(px(1.0))
            .h_full()
            .bg(if self.pulled.is_some() { lit } else { line })
            .child(
                div()
                    .id("grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-4.0))
                    .w(px(9.0))
                    .cursor_col_resize()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                            window.prevent_default();
                            let (width, _) = this.settings.tree(this.width, true);
                            this.pulled = Some((event.position.x, width));
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(4.0))
                            .top_0()
                            .bottom_0()
                            .w(px(1.0))
                            .group_hover("tree edge", |line| line.bg(lit)),
                    ),
            )
    }

    fn pull(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((from, width)) = self.pulled else {
            return;
        };
        let way = f32::from(to.x - from);
        let way = if self.settings.place == TreePlace::Left {
            way
        } else {
            -way
        };
        let width = (width + way).round();
        let width = width.clamp(f32::from(NARROWEST), f32::from(WIDEST)) as u16;
        // Kept once it is let go.
        self.settings.width = width;
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if self.pulled.take().is_some() {
            let width = self.settings.width;
            self.set(|settings| settings.width = width, cx);
        }
    }
}

/// One of the bar's buttons.
fn button(
    name: &'static str,
    which: Icon,
    is_on: bool,
    is_disabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    let color = if is_disabled {
        palette.ghost()
    } else {
        palette.med()
    };
    pressable(name, name)
        .flex_none()
        .justify_center()
        .w(px(30.0))
        .h(px(28.0))
        .rounded(px(7.0))
        .text_color(color)
        .when(is_on, |button| button.bg(palette.fg(0.08)))
        .when(!is_disabled, |button| {
            button.hover(|button| button.bg(palette.fg(0.08)).text_color(palette.high()))
        })
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(which, 15.0).stroke(1.75))
}

/// A thin bar that runs along the top while a file is read.
fn loading(palette: Palette) -> Div {
    use gpui::{Animation, AnimationExt as _};
    let turn = Animation::new(Duration::from_secs(1))
        .repeat()
        .with_easing(curve(easing::EASE_IN_OUT));
    div().size_full().child(
        div()
            .relative()
            .w_full()
            .h(px(2.0))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.3))
                    .bg(palette.fg(0.3))
                    .with_animation("runs", turn, |bar, time| {
                        bar.left(relative(-0.3 + 1.44 * time))
                    }),
            ),
    )
}

impl Render for FilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        self.page.selecting.texts.begin();
        let measured = measured(cx.weak_entity(), |this: &mut Self| &mut this.width);
        let bar = self.bar(palette, cx);
        let view = div()
            .id("files")
            .key_context("Files")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                let held = keys.modifiers;
                if !held.secondary(cx) || held.shift || held.alt {
                    return;
                }
                match keys.key.as_str() {
                    "p" => this.go_to_filter(window, cx),
                    "s" => this.save(),
                    "f" => this.find(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(measured)
            .child(bar);
        if self.now.root.is_none() {
            let text = "Open a session to browse its files.";
            let nothing = empty(icon_of(View::Files), "No folder", text, palette);
            return view.child(div().flex_1().min_h_0().child(nothing));
        }
        if self.width <= 0.0 {
            return view;
        }
        let file = self.file(palette, window, cx);
        let (width, lies_over) = self.settings.tree(self.width, self.now.file.is_some());
        let is_left = self.settings.place == TreePlace::Left;
        let tree = self
            .settings
            .has_tree
            .then(|| self.tree_pane(width, palette, window, cx));
        let edge = (self.settings.has_tree && !lies_over).then(|| self.edge(palette, cx));
        let line = hsla(palette.theme.color.border.subtle);
        let tree = tree.map(|tree| {
            if !lies_over {
                return tree;
            }
            let shadow = BoxShadow {
                color: gpui::black().opacity(0.55),
                offset: gpui::point(px(-18.0), px(0.0)),
                blur_radius: px(40.0),
                spread_radius: px(-18.0),
                inset: false,
            };
            tree.absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .occlude()
                .border_l_1()
                .border_color(line)
                .shadow(vec![shadow])
        });
        let trouble = self.save_trouble(palette, cx);
        let find = self.find_rows(palette, window, cx);
        let file = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .children(trouble)
            .children(find)
            .child(div().flex_1().min_h_0().child(file));
        let is_pulled = self.pulled.is_some();
        let body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .when(is_left, gpui::Styled::flex_row_reverse)
            .child(file)
            .children(edge)
            .children(tree);
        let this = cx.weak_entity();
        view.child(body).when(is_pulled, |view| {
            // The pointer can be anywhere while it pulls.
            view.child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let to = this.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                            let _ = to.update(cx, |this, cx| this.pull(event.position, cx));
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                            let _ = this.update(cx, |this, cx| this.let_go(cx));
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
        })
    }
}

/// What the text of a file is shown by.
type Editor = Entity<EditorState>;
