//! What is open beside a chat, in tabs (`workspace/panes/tabs.tsx`).

mod agent;
mod browser;
mod buttons;
mod changes;
mod files;
mod launch;
mod memories;
mod menu;
pub mod quick_menu;
pub(crate) mod selecting;
mod side_chat;
mod tasks;
mod terminals;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::View;
use gpui::{
    canvas, div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, Bounds, Context,
    DismissEvent, Div, Entity, FocusHandle, FontWeight, MouseButton, Pixels, ScrollHandle,
    SharedString, Stateful, Window,
};

pub use buttons::PanelButtons;
use menu::{open_menu, ViewMenu};

use self::agent::AgentView;
use self::browser::BrowserView;
use self::changes::ChangesView;
use self::files::FilesView;
use self::memories::MemoriesView;
use self::side_chat::SideChatView;
use self::tasks::TasksView;
use self::terminals::Terminals;
use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, mixed, palette, Palette};
use crate::ui::button::{is_ringed, own_focus, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const BAR: f32 = 44.0;
/// How long a view takes to come to the front.
const SHOWS: Duration = Duration::from_millis(180);

/// The icon that stands for a view.
pub fn icon_of(view: View) -> Icon {
    match view {
        View::Changes => Icon::FileDiff,
        View::Browser => Icon::Globe,
        View::Files => Icon::FolderOpen,
        View::Terminal => Icon::Terminal,
        View::Tasks => Icon::ListTodo,
        View::Memories => Icon::Layers,
        View::SideChat => Icon::MessagesSquare,
        View::Agent => Icon::Sparkles,
    }
}

/// The keys that open a view.
pub fn key_of(view: View) -> Option<&'static str> {
    match view {
        View::Changes => Some("Shift+Ctrl+D"),
        View::Browser => Some("Shift+Ctrl+B"),
        View::Files => Some("Shift+Ctrl+F"),
        View::Terminal => Some("Ctrl+`"),
        View::SideChat => Some("Ctrl+;"),
        View::Tasks | View::Memories | View::Agent => None,
    }
}

/// The views that a session has: one that isn't started yet has no folder.
pub fn listed(state: &AppState) -> Vec<View> {
    let is_started = state
        .beside()
        .is_some_and(|session| session.id != draft::ID);
    let has = |view: &View| is_started || *view == View::Browser;
    View::LISTED.into_iter().filter(has).collect()
}

/// What is said beside a view in a list.
pub fn note_of(view: View, state: &AppState) -> Option<String> {
    let open = state.beside()?;
    let server = state.browser.server_at(&open.id);
    fleetify_viewmodel::workspace::note(view, &open.project_path, server.as_deref())
}

/// A square button of a head, 28 px high.
pub fn head_button(
    name: &'static str,
    which: Icon,
    size: f32,
    is_on: bool,
    palette: Palette,
) -> Stateful<Div> {
    let lit =
        |button: gpui::StyleRefinement| button.bg(palette.fg(0.07)).text_color(palette.high());
    let button = pressable(name, name)
        .flex_none()
        .justify_center()
        .h(px(28.0))
        .min_w(px(28.0))
        .rounded(px(7.0))
        .text_color(if is_on { palette.high() } else { palette.dim() })
        .when(is_on, |button| button.bg(palette.fg(0.07)))
        .hover(lit)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(which, size).stroke(1.75));
    titled(button, name)
}

/// A button with words (`.sd-btn`), 26 px high.
pub fn small_button(
    id: &'static str,
    says: &'static str,
    is_primary: bool,
    palette: Palette,
) -> Stateful<Div> {
    let button = pressable(id, says)
        .flex_none()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(label(says));
    if is_primary {
        return button
            .bg(palette.high())
            .text_color(hsla(palette.theme.color.surface.card));
    }
    button
        .bg(palette.fg(0.08))
        .text_color(palette.high())
        .hover(|button| button.bg(palette.fg(0.13)))
}

/// A view's place without anything in it.
pub fn empty(which: Icon, title: &str, text: &str, palette: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .size_full()
        .min_h(px(160.0))
        .px(px(24.0))
        .py(px(40.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(40.0))
                .mb(px(6.0))
                .rounded(px(12.0))
                .bg(palette.fg(0.06))
                .text_color(palette.dim())
                .child(icon(which, 18.0)),
        )
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label(title.to_owned())),
        )
        .child(
            div()
                .max_w(px(260.0))
                .text_size(px(12.5))
                .line_height(gpui::relative(1.5))
                .text_center()
                .text_color(palette.dim())
                .child(paragraph(text.to_owned()).within(px(260.0))),
        )
}

/// The workspace beside the chat of one session.
pub struct WorkspacePanel {
    /// Around all of it, to know whether it has the keyboard.
    focus: FocusHandle,
    state: Entity<AppState>,
    session: String,
    agent: Option<Entity<AgentView>>,
    /// The terminals of each session, for as long as their view is open.
    terminals: HashMap<String, Entity<Terminals>>,
    side_chat: Option<Entity<SideChatView>>,
    /// For as long as they show.
    tasks: Option<Entity<TasksView>>,
    memories: Option<Entity<MemoriesView>>,
    changes: Option<Entity<ChangesView>>,
    files: Option<Entity<FilesView>>,
    /// For as long as its view is open.
    browser: Option<Entity<BrowserView>>,
    /// The view that showed in the last frame.
    shown: Option<View>,
    /// How far the tabs are scrolled, and the last that was brought in sight.
    tabs: ScrollHandle,
    tab_in_sight: Option<View>,
    /// Where the "+" is.
    more_at: Rc<Cell<Bounds<Pixels>>>,
    menu: Option<Entity<ViewMenu>>,
}

impl WorkspacePanel {
    pub fn new(state: Entity<AppState>, session: &str, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| {
            this.let_go(cx);
            cx.notify();
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            state,
            session: session.to_owned(),
            agent: None,
            side_chat: None,
            tasks: None,
            memories: None,
            changes: None,
            files: None,
            browser: None,
            shown: None,
            tabs: ScrollHandle::new(),
            tab_in_sight: None,
            terminals: HashMap::new(),
            more_at: Rc::default(),
            menu: None,
        }
    }

    /// Whether the keyboard is in it.
    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// Shows what is beside the chat of this session.
    pub fn turn_to(&mut self, session: &str, cx: &mut Context<Self>) {
        if self.session != session {
            session.clone_into(&mut self.session);
            self.agent = None;
            self.side_chat = None;
            self.tasks = None;
            self.memories = None;
            self.changes = None;
            self.files = None;
            if let Some(browser) = &self.browser {
                browser.update(cx, |browser, _| browser.turn_to(session));
            }
        }
    }

    fn terminals(&mut self, cx: &mut Context<Self>) -> Entity<Terminals> {
        let shown = self.terminals.get(&self.session).cloned();
        shown.unwrap_or_else(|| {
            let (state, session) = (self.state.clone(), self.session.clone());
            let terminals = cx.new(|cx| Terminals::new(state, &session, cx));
            self.terminals.insert(session, terminals.clone());
            terminals
        })
    }

    fn side_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<SideChatView> {
        let (state, session) = (&self.state, &self.session);
        let make = || cx.new(|cx| SideChatView::new(state.clone(), session, window, cx));
        self.side_chat.get_or_insert_with(make).clone()
    }

    fn tasks(&mut self, cx: &mut Context<Self>) -> Entity<TasksView> {
        let (state, session) = (&self.state, &self.session);
        let make = || cx.new(|cx| TasksView::new(state.clone(), session, cx));
        self.tasks.get_or_insert_with(make).clone()
    }

    fn memories(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<MemoriesView> {
        let (state, session) = (&self.state, &self.session);
        let make = || cx.new(|cx| MemoriesView::new(state.clone(), session, window, cx));
        self.memories.get_or_insert_with(make).clone()
    }

    fn files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<FilesView> {
        let (state, session) = (&self.state, &self.session);
        if let Some(files) = &self.files {
            return files.clone();
        }
        let files = cx.new(|cx| FilesView::new(state.clone(), session, window, cx));
        // Its tab has the name of the file that shows.
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        self.files = Some(files.clone());
        files
    }

    fn browser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<BrowserView> {
        let (state, session) = (&self.state, &self.session);
        let make = || cx.new(|cx| BrowserView::new(state.clone(), session, window, cx));
        self.browser.get_or_insert_with(make).clone()
    }

    fn changes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<ChangesView> {
        let (state, session) = (&self.state, &self.session);
        let make = || cx.new(|cx| ChangesView::new(state.clone(), session, window, cx));
        self.changes.get_or_insert_with(make).clone()
    }

    /// Gives the keyboard to the field of the side chat.
    pub fn ask_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side_chat = self.side_chat(window, cx);
        side_chat.update(cx, |side_chat, cx| side_chat.focus(window, cx));
    }

    /// Ends the terminals that nobody can get to any more.
    fn let_go(&mut self, cx: &mut App) {
        let state = self.state.read(cx);
        let workspaces = &state.workspaces;
        self.terminals
            .retain(|session, _| workspaces.keeps(View::Terminal, session));
        if !workspaces.has(View::Browser) {
            self.browser = None;
        }
        // It is still drawn while it slides away.
        let front = workspaces.beside(&self.session).front();
        let is_there = workspaces.is_open_beside(&self.session)
            || !workspaces.is_split() && state.workspace_takes > 0.0;
        if !is_there || front.is_none() {
            self.shown = None;
        }
        if !is_there || front != Some(View::Tasks) {
            self.tasks = None;
        }
        let follows_files = is_there && front == Some(View::Files);
        self.terminals
            .retain(|session, _| state.session(session).is_some());
        if let Some(files) = self.files.as_ref().filter(|_| !follows_files) {
            files.update(cx, |files, _| files.rest());
        }
    }

    fn turn_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let menu = open_menu(&self.state, self.more_at.clone(), 4.0, false, window, cx);
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.menu.take_if(|menu| *menu == closed);
            cx.notify();
        })
        .detach();
        self.menu = Some(menu);
        cx.notify();
    }

    fn tab(
        &self,
        view: View,
        is_front: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let file = self.files.as_ref().filter(|_| view == View::Files);
        let file = file.and_then(|files| files.read(cx).file_name());
        let name = view.name();
        let which = file.as_ref().map_or(icon_of(view), |_| Icon::File);
        let says = file.unwrap_or_else(|| name.into());
        window.with_id(name, |window| {
            let hover = Hover::of("hover", window, cx);
            let is_over = hover.is_on(cx);
            let focus: FocusHandle = own_focus("tab focus", window, cx);
            let is_ringed = is_ringed(&focus, window, cx);
            let (fill, text) = match (is_front, is_over) {
                (true, _) => (palette.fg(0.08), palette.high()),
                (false, true) => (palette.fg(0.06), palette.high()),
                (false, false) => (palette.fg(0.0), palette.dim()),
            };
            let ring = if is_ringed {
                Some((0.35, 1.5))
            } else {
                is_front.then_some((0.1, 1.0))
            };
            let ring = ring.map(|(strength, width)| {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(9.0))
                    .border(px(width))
                    .border_color(palette.fg(strength))
            });
            let back = mixed(
                palette.theme.color.surface.card,
                palette.theme.color.text.primary,
                0.106,
            );
            let close = is_over.then(|| {
                let close = pressable("Close tab", "Close tab")
                    .absolute()
                    .right(px(5.0))
                    .top(px(6.0))
                    .size(px(18.0))
                    .justify_center()
                    .rounded(px(5.0))
                    .bg(back)
                    .shadow(vec![cast(back, [-8.0, 0.0], 8.0, -2.0)])
                    .text_color(palette.dim())
                    .hover(|close| close.text_color(palette.high()).bg(palette.fg(0.12)))
                    .child(icon(Icon::X, 12.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.change(|workspace| workspace.close_view(view), cx);
                    }));
                titled(close, "Close tab")
            });
            pressable(name, name)
                .role(gpui::Role::Tab)
                .track_focus(&focus)
                .relative()
                .flex_none()
                .gap(px(8.0))
                .h(px(30.0))
                .pl(px(10.0))
                .pr(px(12.0))
                .rounded(px(9.0))
                .bg(fill)
                .text_size(px(13.5))
                .text_color(text)
                .on_hover(hover.listen())
                .child(icon(which, 14.0).stroke(1.75))
                .child(div().max_w(px(180.0)).child(label(says).cut()))
                .children(ring)
                .children(close)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|workspace| workspace.show(view), cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        this.change(|workspace| workspace.close_view(view), cx);
                    }),
                )
                .into_any_element()
        })
    }

    fn change(
        &self,
        change: impl FnOnce(&mut fleetify_viewmodel::workspace::Workspace),
        cx: &mut Context<Self>,
    ) {
        self.state
            .update(cx, |state, cx| state.change_workspace(change, cx));
    }

    fn bar(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let workspaces = &self.state.read(cx).workspaces;
        let workspace = workspaces.beside(&self.session).clone();
        let front = workspace.front();
        if self.tab_in_sight != front {
            self.tab_in_sight = front;
            let views = workspace.views();
            if let Some(at) = views.iter().position(|view| Some(*view) == front) {
                self.tabs.scroll_to_item(at);
            }
        }
        let mut tabs = Vec::new();
        for view in workspace.views() {
            tabs.push(self.tab(*view, front == Some(*view), palette, window, cx));
        }
        let more = (!tabs.is_empty()).then(|| {
            let at = self.more_at.clone();
            let place = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
                .absolute()
                .inset_0();
            let is_open = self.menu.is_some();
            let lit = |button: gpui::StyleRefinement| {
                button.bg(palette.fg(0.08)).text_color(palette.high())
            };
            let button = pressable("Open another view", "Open another view")
                .relative()
                .flex_none()
                .justify_center()
                .size(px(26.0))
                .rounded(px(7.0))
                .text_color(if is_open {
                    palette.high()
                } else {
                    palette.dim()
                })
                .when(is_open, |button| button.bg(palette.fg(0.08)))
                .hover(lit)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(place)
                .child(icon(Icon::Plus, 14.0))
                .on_click(cx.listener(|this, _, window, cx| this.turn_menu(window, cx)));
            titled(button, "Open another view")
        });
        let options = match front {
            Some(View::Terminal) => {
                let terminals = self.terminals(cx);
                let options = |terminals: &mut Terminals, cx: &mut Context<Terminals>| {
                    terminals.options(palette, cx).into_any_element()
                };
                Some(terminals.update(cx, options))
            }
            Some(View::SideChat) => {
                let side_chat = self.side_chat(window, cx);
                side_chat.update(cx, |side_chat, cx| {
                    let options = side_chat.options(palette, cx);
                    options.map(IntoElement::into_any_element)
                })
            }
            Some(View::Tasks) => {
                let tasks = self.tasks(cx);
                tasks.update(cx, |tasks, cx| {
                    let options = tasks.options(palette, cx);
                    options.map(IntoElement::into_any_element)
                })
            }
            Some(View::Memories) => {
                let memories = self.memories(window, cx);
                memories.update(cx, |memories, cx| {
                    let options = memories.options(palette, cx);
                    options.map(IntoElement::into_any_element)
                })
            }
            _ => None,
        };
        let workspaces = &self.state.read(cx).workspaces;
        let has_more_room = workspaces.inside().is_none() && !workspaces.is_split();
        let is_wide = workspace.is_wide();
        let (name, which) = if is_wide {
            ("Back to the side", Icon::Minimize)
        } else {
            ("Full size", Icon::Maximize)
        };
        let wide = head_button(name, which, 15.0, is_wide, palette).on_click(cx.listener(
            |this, _, _, cx| this.change(fleetify_viewmodel::workspace::Workspace::turn_wide, cx),
        ));
        let hide = head_button("Hide panel", Icon::PanelRight, 16.0, true, palette).on_click(
            cx.listener(|this, _, _, cx| {
                this.change(fleetify_viewmodel::workspace::Workspace::close, cx);
            }),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(BAR))
            .pl(px(10.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .min_w_0()
                    .gap(px(4.0))
                    .overflow_x_scroll()
                    .track_scroll(&self.tabs)
                    .children(tabs),
            )
            .children(more)
            .child(div().flex_1())
            .children(options)
            // Inside of an agent on Fleet's map there is no more room, nor beside
            // one of several chats.
            .children(has_more_room.then_some(wide))
            .child(hide)
    }

    fn body(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspaces = &self.state.read(cx).workspaces;
        let Some(view) = workspaces.beside(&self.session).front() else {
            return launch::list(&self.state, palette, window, cx).into_any_element();
        };
        if self.shown.replace(view) != Some(view) {
            if let Some(memories) = self.memories.as_ref().filter(|_| view == View::Memories) {
                memories.read(cx).come_back();
            }
            if let Some(changes) = self.changes.as_ref().filter(|_| view == View::Changes) {
                changes.read(cx).come_back();
            }
            if let Some(browser) = self.browser.as_ref().filter(|_| view == View::Browser) {
                browser.update(cx, |browser, _| browser.come_back());
            }
            if let Some(files) = &self.files {
                let shows = view == View::Files;
                files.update(cx, |files, cx| files.turn(shows, window, cx));
            }
        }
        let shown = match view {
            View::Terminal => self.terminals(cx).into_any_element(),
            View::Files => self.files(window, cx).into_any_element(),
            View::Changes => self.changes(window, cx).into_any_element(),
            View::Memories => self.memories(window, cx).into_any_element(),
            View::Tasks => self.tasks(cx).into_any_element(),
            View::SideChat => self.side_chat(window, cx).into_any_element(),
            View::Browser => self.browser(window, cx).into_any_element(),
            View::Agent => {
                let (state, session) = (self.state.clone(), self.session.clone());
                self.agent
                    .get_or_insert_with(|| cx.new(|cx| AgentView::new(state, &session, cx)))
                    .clone()
                    .into_any_element()
            }
        };
        let shows = Animation::new(SHOWS).with_easing(curve(easing::EASE));
        div()
            .size_full()
            .child(shown)
            .with_animation(SharedString::from(view.name()), shows, |shown, time| {
                shown.opacity(time).mt(px(3.0 * (1.0 - time)))
            })
            .into_any_element()
    }
}

impl Render for WorkspacePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let bar = self.bar(palette, window, cx);
        let body = self.body(palette, window, cx);
        div()
            .id("workspace")
            .track_focus(&self.focus)
            .occlude()
            .flex()
            .flex_col()
            .size_full()
            .bg(hsla(palette.theme.color.surface.card))
            .border_l_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// Opens the workspace with what it had, or hides it.
pub fn toggle(state: &Entity<AppState>, cx: &mut App) {
    state.update(cx, |state, cx| {
        state.change_workspace(fleetify_viewmodel::workspace::Workspace::toggle, cx);
    });
}
