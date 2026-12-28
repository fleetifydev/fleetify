//! The window's layout (`layout/app-shell.tsx`): the title bar over the
//! sidebar and the page, and what opens over them.

use std::time::Duration;

use fleetify_host::backend_ready::BackendStart;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::branches::GitKey;
use fleetify_viewmodel::navigation::Page;
use fleetify_viewmodel::sessions::list::Entry;
use fleetify_viewmodel::tour::Spot;
use fleetify_viewmodel::workspace::View;
use gpui::{
    actions, div, prelude::*, px, AnyView, App, Context, CursorStyle, Decorations, DragMoveEvent,
    Empty, Entity, FocusHandle, Focusable, KeyBinding, KeyContext, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, ResizeEdge, StyleRefinement, Subscription, Task, Window,
};
use gpui_base::motion::transition;

use crate::chat::{self, ChatPage};
use crate::command_palette;
use crate::fleet::{self, unavailable, FleetPage, FleetPanel, NextWaiting, PreviousWaiting};
use crate::launch::way_in::{shows, Part, WayIn};
use crate::launch::{self, sync_notice};
use crate::library::LibraryPage;
use crate::overlays::Overlays;
use crate::panes::Panes;
use crate::plugins::PluginsPage;
use crate::remote::Prompts;
use crate::routines::RoutinesPage;
use crate::settings::parts::line;
use crate::settings::{SettingsPage, Tab};
use crate::sidebar::{self, Sidebar};
use crate::state::{AppState, PAGE_GAP, SIDEBAR_WIDTHS};
use crate::theme::{hsla, palette, Palette};
use crate::title_bar::{self, TitleBar};
use crate::tour;
use crate::ui::glow::Glow;
use crate::ui::held::Held;
use crate::ui::mark::{FleetPlace, FleetUnderway};
use crate::ui::motion::over;
use crate::ui::nudged;
use crate::ui::text::{label, lettered, paragraph};
use crate::ui::tooltip;
use crate::waiting::WaitingNotice;
use crate::workspace::{self, WorkspacePanel};

actions!(
    fleetify,
    [
        ToggleSidebar,
        /// Closes what is open, or goes back to Fleet.
        Cancel,
        ArchiveSession,
        /// Shows or hides what is open beside the chat.
        TogglePanel,
        NewSession,
        OpenPalette,
        OpenSettings,
        /// Stops all agents, whatever lies over the page.
        StopEverything
    ]
);

/// Opens the session with this place in the list, from 1.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = fleetify, no_json)]
pub struct OpenNth(pub u8);

/// Opens a view beside the chat.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = fleetify, no_json)]
pub struct OpenView(pub View);

/// Does something with git in the folder of the open session.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = fleetify, no_json)]
pub struct PressGit(pub GitKey);

/// The shortcuts of `lib/keyboard-shortcuts.ts` for what is in this app.
pub fn bind_keys(cx: &mut App) {
    chat::bind_keys(cx);
    fleet::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-s", ToggleSidebar, None),
        KeyBinding::new("ctrl-w", ArchiveSession, None),
        KeyBinding::new("ctrl-k", OpenPalette, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-t", NewSession, None),
        KeyBinding::new("ctrl-shift-.", TogglePanel, None),
        KeyBinding::new("ctrl-shift->", TogglePanel, None),
        KeyBinding::new("ctrl-shift-d", OpenView(View::Changes), None),
        KeyBinding::new("ctrl-shift-p", OpenView(View::Browser), None),
        KeyBinding::new("ctrl-shift-b", OpenView(View::Browser), None),
        KeyBinding::new("ctrl-shift-f", OpenView(View::Files), None),
        KeyBinding::new("ctrl-`", OpenView(View::Terminal), None),
        KeyBinding::new("ctrl-;", OpenView(View::SideChat), None),
        KeyBinding::new("ctrl-shift-y", PressGit(GitKey::Push), None),
        KeyBinding::new("ctrl-shift-m", PressGit(GitKey::Merge), None),
        KeyBinding::new("ctrl-shift-l", PressGit(GitKey::Pull), None),
        KeyBinding::new("ctrl-shift-g", PressGit(GitKey::OpenPull), None),
        KeyBinding::new("ctrl-shift-a", StopEverything, None),
        KeyBinding::new("escape", Cancel, Some("Shell")),
    ]);
    const NTHS: [&str; 9] = [
        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9",
    ];
    let nths = (1..).zip(NTHS);
    cx.bind_keys(nths.map(|(nth, keys)| KeyBinding::new(keys, OpenNth(nth), None)));
}

/// How far a panel has come in this frame, and how much of it shows.
#[derive(Clone, Copy)]
struct Comes {
    slid: f32,
    shows: f32,
}

impl Comes {
    fn now(panel: &'static str, is_open: bool, window: &mut Window, cx: &mut App) -> Self {
        let whole = if is_open { 1.0 } else { 0.0 };
        window.with_id(panel, |window| {
            let moves = over(PANEL_MOVES, easing::SNAP);
            let fades = over(PANEL_FADES, easing::EASE);
            Self {
                slid: transition("slid", whole, moves, window, cx),
                shows: transition("shows", whole, fades, window, cx),
            }
        })
    }
}

/// The sidebar's edge, while it is dragged.
struct SidebarEdge;

/// The same of Fleet's panel.
struct PanelEdge;

/// How long the panel takes to open and to close, and to fade.
const PANEL_MOVES: Duration = Duration::from_millis(300);
const PANEL_FADES: Duration = Duration::from_millis(240);
/// How far it slides within its place meanwhile.
const PANEL_SLIDES: f32 = 14.0;

pub struct Shell {
    state: Entity<AppState>,
    title_bar: Entity<TitleBar>,
    sidebar: Entity<Sidebar>,
    fleet_underway: Entity<FleetUnderway>,
    overlays: Entity<Overlays>,
    _prompts: Entity<Prompts>,
    waiting: Entity<WaitingNotice>,
    _keys: Subscription,
    /// Waits for the moment to show the tour of the first launch.
    _tour: Task<()>,
    /// The chat of the session that is open: of several the one that the keys
    /// are for.
    chat: Option<Entity<ChatPage>>,
    /// They draw it, or all of them.
    panes: Entity<Panes>,
    /// Fleet's page, while it is open.
    fleet: Option<Entity<FleetPage>>,
    /// The panel beside it, from when it is first open.
    panel: Option<Entity<FleetPanel>>,
    /// What is open beside the chat, from when it is first open.
    workspace: Option<Entity<WorkspacePanel>>,
    /// The settings, while they are over the rest.
    settings: Option<Entity<SettingsPage>>,
    /// The library, while it is. The settings may be over it.
    library: Option<Entity<LibraryPage>>,
    plugins: Option<Entity<PluginsPage>>,
    routines: Option<Entity<RoutinesPage>>,
    glow: Glow,
    focus: FocusHandle,
    /// Where the pointer last was while it drags an edge.
    edge_at: Pixels,
}

impl Shell {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let launch = state.read(cx).launch.clone();
        cx.observe(&launch, |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, window, _| window.refresh())
            .detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // The shortcuts reach the window's views only along the focused one.
        cx.on_focus_lost(window, |this, window, cx| {
            let open = this
                .busy(cx)
                .and_then(|over| over.read(cx).focus().cloned());
            let map = this.fleet.as_ref().filter(|_| !this.is_busy(cx));
            let map = map.map(|fleet| fleet.focus_handle(cx));
            let next = open.or(map).unwrap_or_else(|| this.focus.clone());
            next.focus(window, cx);
        })
        .detach();
        // Another window hears of the keys that are let go meanwhile.
        cx.observe_window_activation(window, |this, _, cx| {
            this.state
                .update(cx, |state, _| state.held = Held::default());
        })
        .detach();
        // Seen here before a shortcut takes it.
        let (keys, handle) = (state.clone(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() == handle {
                keys.update(cx, |state, _| state.held.pressed(&event.keystroke));
            }
        });
        let fleet_place = FleetPlace::default();
        let (overlays, remote) = {
            let state = state.read(cx);
            (state.overlays.clone(), state.remote.clone())
        };
        sync_notice::ask(&state, window, cx);
        Self {
            _keys: keys,
            _tour: Self::wait_for_tour(&state, window, cx),
            _prompts: cx.new(|cx| Prompts::new(remote, overlays.clone(), window, cx)),
            title_bar: cx.new(|cx| TitleBar::new(state.clone(), cx)),
            waiting: cx.new(|cx| WaitingNotice::new(state.clone(), window, cx)),
            fleet_underway: cx.new(|_| FleetUnderway::new(fleet_place.clone())),
            sidebar: cx.new(|cx| Sidebar::new(state.clone(), fleet_place, window, cx)),
            overlays,
            chat: None,
            panes: cx.new(|cx| Panes::new(state.clone(), cx)),
            fleet: None,
            panel: None,
            workspace: None,
            settings: None,
            library: None,
            plugins: None,
            routines: None,
            glow: Glow::default(),
            focus,
            edge_at: px(0.0),
            state,
        }
    }

    /// Opens the tour of the first launch once the sessions show and nothing
    /// lies over them, unless the user saw it.
    fn wait_for_tour(
        state: &Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        if !tour::is_due(state.read(cx)) {
            return Task::ready(());
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut was_clear = false;
            loop {
                cx.background_executor().timer(tour::RESTS).await;
                let is_open = this.update_in(cx, |this, window, cx| {
                    let state = this.state.read(cx);
                    let is_there = state.way_in.as_ref().is_none_or(WayIn::is_over);
                    let is_clear = is_there && state.list().loaded && !this.is_busy(cx);
                    // The sessions get a moment to show first.
                    let is_due = std::mem::replace(&mut was_clear, is_clear) && is_clear;
                    is_due && tour::open(&this.state, window, cx)
                });
                // Or the window is gone.
                if is_open.unwrap_or(true) {
                    return;
                }
            }
        })
    }

    /// Whether a menu, a dialog, the settings or the library are open. The
    /// shortcuts wait then.
    fn is_busy(&self, cx: &App) -> bool {
        self.busy(cx).is_some() || self.state.read(cx).is_covered()
    }

    /// Where a menu or a dialog is open: over the window, or else over the page,
    /// if that shows.
    fn busy(&self, cx: &App) -> Option<Entity<Overlays>> {
        let on_page = || {
            let plugins = self.plugins.as_ref().map(|page| page.read(cx).over());
            let routines = || self.routines.as_ref().map(|page| page.read(cx).over());
            let over = plugins.or_else(routines)?;
            (!self.state.read(cx).is_covered()).then(|| over.clone())
        };
        if self.overlays.read(cx).is_busy() {
            return Some(self.overlays.clone());
        }
        on_page().filter(|over| over.read(cx).is_busy())
    }

    fn open_nth(&mut self, nth: u8, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let id = state
                .list()
                .entries
                .iter()
                .find_map(|entry| match &**entry {
                    Entry::Session(row) if row.shortcut == Some(nth) => Some(row.id.clone()),
                    _ => None,
                });
            if let Some(id) = id {
                state.open_session(&id, cx);
            }
        });
    }

    /// The sidebar, and the strip on its edge to make it wider by.
    fn sidebar(
        &self,
        width: f32,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let line = sidebar::line(palette);
        let whole = StyleRefinement::default().size_full();
        let is_working = self.state.read(cx).is_fleet_working();
        let way = self.state.read(cx).way_in.clone();
        sidebar::panel(width, palette)
            .opacity(shows(way.as_ref(), Part::Sidebar, window))
            .child(self.sidebar.clone().cached(whole))
            .child(self.state.read(cx).spots.mark(Spot::Sidebar))
            .children(is_working.then(|| self.fleet_underway.clone()))
            .child(
                div()
                    .id("sidebar-edge")
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(sidebar::EDGE))
                    .cursor(CursorStyle::ResizeColumn)
                    .hover(|style| style.bg(line))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, _| {
                            this.edge_at = event.position.x;
                        }),
                    )
                    .on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| Empty)),
            )
    }

    /// The chat of the session that is open, once the core is up.
    fn chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<ChatPage>> {
        let open = {
            let state = self.state.read(cx);
            let is_up = !matches!(state.start, BackendStart::Failed(_) | BackendStart::Pending);
            let open = state.open().filter(|_| is_up);
            open.map(|session| (session.id.clone(), state.draft_number()))
        };
        let is_split = {
            let state = self.state.read(cx);
            state.panes.is_split() && state.draft().is_none() && open.is_some()
        };
        if is_split {
            let had = self.chat.take();
            let panes = self.panes.clone();
            self.chat = panes.update(cx, |panes, cx| panes.split(had, window, cx));
            return self.chat.clone();
        }
        let is_shown = match (&self.chat, &open) {
            (Some(chat), Some((id, draft))) => chat.read(cx).is_of(id, *draft),
            (chat, open) => chat.is_none() && open.is_none(),
        };
        if !is_shown {
            let before = self.chat.take();
            let state = self.state.clone();
            // The last one of several goes on.
            let left = open.as_ref().filter(|(_, draft)| draft.is_none());
            let left = left.and_then(|(id, _)| self.panes.read(cx).left(id));
            if let Some(left) = &left {
                let composer = left.read(cx).composer_view().clone();
                composer.focus_handle(cx).focus(window, cx);
            }
            self.chat = left.or_else(|| {
                open.map(|(id, _)| cx.new(|cx| ChatPage::new(state, &id, before, window, cx)))
            });
        }
        if let Some(chat) = &self.chat {
            chat.update(cx, |chat, _| chat.set_room(None));
        }
        let shown = self.chat.clone().zip(self.state.read(cx).open());
        let shown = shown.map(|(chat, session)| (chat, session.id.clone()));
        let waits = shown.is_none() && self.state.read(cx).panes.is_split();
        self.panes.update(cx, |panes, _| {
            if waits {
                panes.rest();
            } else {
                panes.show(shown);
            }
        });
        self.chat.clone()
    }

    /// Fleet's page, if that is what is open.
    fn fleet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<FleetPage>> {
        let is_shown = {
            let state = self.state.read(cx);
            !matches!(state.start, BackendStart::Failed(_) | BackendStart::Pending)
                && matches!(state.page(), None | Some(Page::Fleet))
                && state.lineup().features.fleet
                && state.list().loaded
        };
        if !is_shown {
            self.fleet = None;
            self.panel = None;
        } else if self.fleet.is_none() {
            let state = self.state.clone();
            self.fleet = Some(cx.new(|cx| FleetPage::new(state, window, cx)));
        }
        self.fleet.clone()
    }

    /// The panel beside Fleet's page, as much of it as shows in this frame.
    fn panel(
        &mut self,
        page: &Entity<FleetPage>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let (is_open, width) = {
            let state = self.state.read(cx);
            let whole = f32::from(window.viewport_size().width);
            (state.panel_open, state.panel_in(whole))
        };
        let is_open = is_open && !page.read(cx).is_in_agent(cx);
        let comes = Comes::now("panel", is_open, window, cx);
        // A new width holds at once: only opening and closing take their time.
        let takes = comes.slid * width;
        self.state.update(cx, |state, _| state.panel_takes = takes);
        if self.panel.is_none() && is_open {
            // It comes in by itself if it was open before the page was.
            let comes_in = takes > 0.0;
            let state = self.state.clone();
            self.panel = Some(cx.new(|cx| FleetPanel::new(state, comes_in, window, cx)));
        }
        let panel = self.panel.clone()?;
        panel.update(cx, |panel, cx| panel.set_shown(is_open, width, cx));
        (takes > 0.0).then(|| Self::beside(panel.into(), comes, width, is_open, palette, cx))
    }

    /// What is open beside the chat, likewise. It is kept while it is hidden.
    fn workspace(
        &mut self,
        id: &'static str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let whole = f32::from(window.viewport_size().width);
        let (session, is_open, is_wide, width) = {
            let state = self.state.read(cx);
            let workspace = state.workspaces.now();
            let width = if workspace.is_wide() {
                (whole - PAGE_GAP) / 2.0
            } else {
                state.panel_in(whole)
            };
            let session = state.beside().map(|session| session.id.clone());
            let is_open = session.is_some() && state.workspaces.is_open();
            (session, is_open, workspace.is_wide(), width)
        };
        let comes = Comes::now(id, is_open, window, cx);
        let takes = comes.slid * width;
        self.state
            .update(cx, |state, _| state.workspace_takes = takes);
        if self.workspace.is_none() && !is_open {
            return None;
        }
        let shown = match session {
            Some(session) => self.workspace_of(&session, cx),
            None => self.workspace.clone()?,
        };
        if !is_open && shown.read(cx).has_keyboard(window, cx) {
            // What isn't seen doesn't take it.
            self.focus.focus(window, cx);
        }
        let has_edge = is_open && !is_wide;
        (takes > 0.0).then(|| Self::beside(shown.into(), comes, width, has_edge, palette, cx))
    }

    /// What is beside the chat of `session`.
    fn workspace_of(&mut self, session: &str, cx: &mut Context<Self>) -> Entity<WorkspacePanel> {
        let state = &self.state;
        let make = || cx.new(|cx| WorkspacePanel::new(state.clone(), session, cx));
        let shown = self.workspace.get_or_insert_with(make).clone();
        shown.update(cx, |shown, cx| shown.turn_to(session, cx));
        shown
    }

    /// Opens a view of the workspace, if the session that shows has it.
    fn open_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        if self.is_busy(cx) || !workspace::listed(state).contains(&view) {
            return;
        }
        let Some(session) = state.beside().map(|session| session.id.clone()) else {
            return;
        };
        self.state.update(cx, |state, cx| {
            state.change_workspace(|workspace| workspace.open(view), cx);
        });
        if view == View::SideChat {
            let is_split = self.state.read(cx).workspaces.is_split();
            let workspace = if is_split {
                self.panes.update(cx, |panes, cx| panes.workspace(cx))
            } else {
                Some(self.workspace_of(&session, cx))
            };
            if let Some(workspace) = workspace {
                workspace.update(cx, |workspace, cx| workspace.ask_aside(window, cx));
            }
        }
    }

    /// A panel against the window's edge. It keeps its width while it opens.
    fn beside(
        panel: AnyView,
        comes: Comes,
        width: f32,
        has_edge: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let edge = has_edge.then(|| {
            div()
                .id("panel-edge")
                .absolute()
                .top_0()
                .left_0()
                .bottom_0()
                .w(px(6.0))
                .cursor(CursorStyle::ResizeColumn)
                .hover(|style| style.bg(line(palette)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, _| {
                        this.edge_at = event.position.x;
                    }),
                )
                .on_drag(PanelEdge, |_, _, _, cx| cx.new(|_| Empty))
        });
        div()
            .relative()
            .flex_none()
            .w(px(comes.slid * width))
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-PANEL_SLIDES * (1.0 - comes.slid)))
                    .w(px(width))
                    .opacity(comes.shows)
                    .child(panel.cached(StyleRefinement::default().size_full())),
            )
            .children(edge)
    }

    /// Fleet's map, when a key that was pressed is for it: nothing is open over
    /// it and nobody types.
    fn keyed_fleet(&self, window: &Window, cx: &App) -> Option<Entity<FleetPage>> {
        let is_typing = || {
            let around = window.context_stack();
            around.iter().any(|context| context.contains("Input"))
        };
        let fleet = self.fleet.as_ref().filter(|_| !self.is_busy(cx))?;
        (fleet.read(cx).has_map() && !is_typing()).then(|| fleet.clone())
    }

    /// Whether the keyboard is in what is open beside the page.
    fn is_beside(&self, window: &Window, cx: &App) -> bool {
        let workspace = self.workspace.as_ref();
        workspace.is_some_and(|one| one.read(cx).has_keyboard(window, cx))
    }

    /// Goes on to the next session that waits for the user on Fleet's map.
    fn step_waiting(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.keyed_fleet(window, cx) {
            Some(fleet) => fleet.update(cx, |fleet, cx| fleet.step_waiting(forward, window, cx)),
            None => cx.propagate(),
        }
    }

    /// The settings, if they are open. The rest of the window waits meanwhile.
    fn settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SettingsPage>> {
        let shown = self.state.read(cx).settings;
        if shown.is_none() {
            self.settings = None;
        } else if self.settings.is_none() {
            let state = self.state.clone();
            self.settings = Some(cx.new(|cx| SettingsPage::new(state, window, cx)));
        }
        self.settings.clone()
    }

    /// The library, if it is open.
    fn library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<LibraryPage>> {
        if !self.state.read(cx).library_open {
            self.library = None;
        } else if self.library.is_none() {
            let state = self.state.clone();
            self.library = Some(cx.new(|cx| LibraryPage::new(state, window, cx)));
        }
        self.library.clone()
    }

    /// The plugins, if they are what is open.
    fn plugins(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<PluginsPage>> {
        let is_shown = {
            let state = self.state.read(cx);
            !matches!(state.start, BackendStart::Failed(_) | BackendStart::Pending)
                && state.page() == Some(Page::Plugins)
        };
        if !is_shown {
            self.plugins = None;
        } else if self.plugins.is_none() {
            let state = self.state.clone();
            self.plugins = Some(cx.new(|cx| PluginsPage::new(state, window, cx)));
        }
        self.plugins.clone()
    }

    /// The routines, if they are what is open.
    fn routines(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<RoutinesPage>> {
        let is_shown = {
            let state = self.state.read(cx);
            !matches!(state.start, BackendStart::Failed(_) | BackendStart::Pending)
                && state.page() == Some(Page::Routines)
        };
        if !is_shown {
            self.routines = None;
        } else if self.routines.is_none() {
            let state = self.state.clone();
            self.routines = Some(cx.new(|cx| RoutinesPage::new(state, window, cx)));
        }
        self.routines.clone()
    }

    /// What the page area says while the core starts, or once it couldn't.
    fn page(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let is_up = !matches!(state.start, BackendStart::Failed(_) | BackendStart::Pending);
        let has_fleet = state.lineup().features.fleet;
        let is_fleet = matches!(state.page(), None | Some(Page::Fleet));
        if is_up && is_fleet && !has_fleet {
            return div()
                .flex_1()
                .h_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                // What is dragged by, as in a chat.
                .pt(px(44.0))
                .child(unavailable(palette, window, cx));
        }
        // Fleet's page comes with the sessions, which takes a moment.
        if is_up && is_fleet {
            return div().flex_1();
        }
        let (title, message) = match &state.start {
            BackendStart::Failed(why) => (
                "Fleetify's core didn't start".to_owned(),
                format!("{why:?}"),
            ),
            _ => ("Starting…".to_owned(), String::new()),
        };
        div()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .child(
                div()
                    .max_w_full()
                    .flex()
                    .text_color(palette.med())
                    .child(label(title).cut()),
            )
            .child(
                div()
                    .max_w(px(420.0))
                    .text_color(palette.dim())
                    .child(paragraph(message)),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (width, is_open) = {
            let state = self.state.read(cx);
            // What is as wide as it gets has its room.
            let is_open = state.sidebar_open && !state.has_wide_workspace();
            (state.sidebar_width, is_open)
        };
        let settings = self.settings(window, cx);
        let library = self.library(window, cx);
        let over: Option<AnyView> = match settings {
            Some(settings) => Some(settings.into()),
            None => library.map(Into::into),
        };
        let shows_sidebar = is_open && over.is_none();
        self.state.read(cx).other_devices.set_seen(shows_sidebar);
        let glow = over.is_none().then(|| {
            let size = window.viewport_size();
            self.glow.layer(size, window.scale_factor(), palette)
        });
        let warning = over.is_none().then(|| {
            let launch = self.state.read(cx).launch.clone();
            launch::warning(&launch, palette, window, cx)
        });
        let launch = self.state.read(cx).launch.clone();
        let is_afloat = over.is_some();
        let update = launch::update(&launch, is_afloat, palette, window, cx);
        let (update, afloat) = if is_afloat {
            (None, update)
        } else {
            (update, None)
        };
        let title_bar = div().flex_none().w_full().h(px(title_bar::HEIGHT)).child(
            self.title_bar
                .clone()
                .cached(StyleRefinement::default().size_full()),
        );
        let below = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .pr(px(PAGE_GAP))
            .map(|below| {
                if let Some(over) = over {
                    return below.child(over);
                }
                let below =
                    below.children(is_open.then(|| self.sidebar(width, palette, window, cx)));
                let plugins = self.plugins(window, cx);
                let routines = self.routines(window, cx);
                if self.chat(window, cx).is_some() {
                    self.fleet = None;
                    self.panel = None;
                    let is_split = self.state.read(cx).workspaces.is_split();
                    // Each of several has its own beside it.
                    let workspace = if is_split {
                        self.state
                            .update(cx, |state, _| state.workspace_takes = 0.0);
                        None
                    } else {
                        self.workspace("workspace", palette, window, cx)
                    };
                    return below.child(self.panes.clone()).children(workspace);
                }
                if let Some(plugins) = plugins {
                    self.fleet = None;
                    self.panel = None;
                    return below.child(plugins);
                }
                if let Some(routines) = routines {
                    self.fleet = None;
                    self.panel = None;
                    return below.child(routines);
                }
                match self.fleet(window, cx) {
                    Some(fleet) => {
                        let panel = self.panel(&fleet, palette, window, cx);
                        let is_inside = self.state.read(cx).workspaces.inside().is_some();
                        let workspace = if is_inside {
                            self.workspace("agent workspace", palette, window, cx)
                        } else {
                            // The next one opens anew, and until then has no room.
                            let _ = Comes::now("agent workspace", false, window, cx);
                            self.state
                                .update(cx, |state, _| state.workspace_takes = 0.0);
                            None
                        };
                        below.child(fleet).children(panel).children(workspace)
                    }
                    None => {
                        let state = self.state.read(cx);
                        let is_there =
                            state.list().loaded || matches!(state.start, BackendStart::Failed(_));
                        if let Some(way) = state.way_in.as_ref().filter(|_| is_there) {
                            way.lands_nowhere();
                        }
                        below.child(self.page(palette, window, cx))
                    }
                }
            });
        let mut context = KeyContext::default();
        context.add("Shell");
        // Tab and the like are for what is beside an agent's page while the keyboard
        // is there.
        if self.fleet.is_some() && !self.is_beside(window, cx) {
            context.add(fleet::CONTEXT);
        }
        div()
            .id("shell")
            .key_context(context)
            .track_focus(&self.focus)
            .capture_any_mouse_down(|event, _, cx| tooltip::pressed(event.position, cx))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.is_held {
                    this.state.update(cx, |state, _| state.held.repeats());
                }
            }))
            .capture_key_up(cx.listener(|this, event, _, cx| {
                this.state.update(cx, |state, _| state.held.let_go(event));
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hsla(palette.theme.color.surface.card))
            .map(|shell| lettered(shell, palette))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                if !this.is_busy(cx) {
                    this.state.update(cx, |state, cx| state.toggle_sidebar(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                if let Some(over) = this.busy(cx) {
                    over.update(cx, |over, cx| over.close_top(cx));
                    return;
                }
                if this.state.read(cx).is_covered() {
                    this.state.update(cx, |state, cx| state.uncover(cx));
                    return;
                }
                if this
                    .chat
                    .clone()
                    .is_some_and(|chat| chat.update(cx, |chat, cx| chat.escape(cx)))
                {
                    return;
                }
                if let Some(fleet) = this.fleet.clone() {
                    fleet.update(cx, |fleet, cx| fleet.escape(window, cx));
                    return;
                }
                this.state.update(cx, |state, cx| {
                    if state.open().is_some() {
                        state.show(Page::Fleet, cx);
                    }
                });
            }))
            .on_action(cx.listener(|this, _: &NextWaiting, window, cx| {
                this.step_waiting(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousWaiting, window, cx| {
                this.step_waiting(false, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // What is typed beside an agent's page isn't the page's, but for the
                // key that hides it.
                let keys = &event.keystroke;
                let hides = keys.key == "i" && !keys.modifiers.modified();
                if !hides && this.is_beside(window, cx) {
                    return;
                }
                if let Some(fleet) = this.keyed_fleet(window, cx) {
                    let repeats = this.state.read(cx).held.is_repeated();
                    if fleet.update(cx, |fleet, cx| fleet.key(event, repeats, window, cx)) {
                        cx.stop_propagation();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &ArchiveSession, _, cx| {
                if this.is_busy(cx) {
                    return;
                }
                this.state.update(cx, |state, cx| {
                    let open = state.open().filter(|_| state.draft().is_none());
                    if let Some(id) = open.map(|session| session.id.clone()) {
                        state.archive(&id, cx);
                    }
                });
            }))
            .on_action(cx.listener(|this, _: &TogglePanel, _, cx| {
                if !this.is_busy(cx) && this.state.read(cx).beside().is_some() {
                    workspace::toggle(&this.state, cx);
                }
            }))
            .on_action(cx.listener(|this, OpenView(view): &OpenView, window, cx| {
                this.open_view(*view, window, cx);
            }))
            .on_action(cx.listener(|this, PressGit(key): &PressGit, window, cx| {
                // Held, it does so once.
                if this.is_busy(cx) || this.state.read(cx).held.is_repeated() {
                    return;
                }
                if let Some(chat) = &this.chat {
                    let composer = chat.read(cx).composer_view().clone();
                    composer.update(cx, |composer, cx| composer.git_key(*key, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &StopEverything, _, cx| {
                this.state.read(cx).stop_everything();
            }))
            .on_action(cx.listener(|this, _: &NewSession, _, cx| {
                if !this.is_busy(cx) {
                    this.state.update(cx, |state, cx| state.new_session(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                if this.busy(cx).is_some() {
                    return;
                }
                if this.state.read(cx).is_covered() {
                    return command_palette::open(&this.state, window, cx);
                }
                if let Some(plugins) = &this.plugins {
                    if plugins.update(cx, |plugins, cx| plugins.search(window, cx)) {
                        return;
                    }
                }
                // On the map everything is found from the island.
                match this.fleet.as_ref().filter(|fleet| fleet.read(cx).has_map()) {
                    Some(fleet) => fleet.update(cx, |fleet, cx| fleet.search(window, cx)),
                    None => command_palette::open(&this.state, window, cx),
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                if !this.is_busy(cx) {
                    this.state
                        .update(cx, |state, cx| state.open_settings(Tab::General, cx));
                }
            }))
            .on_action(cx.listener(|this, OpenNth(nth), _, cx| {
                if !this.is_busy(cx) {
                    this.open_nth(*nth, cx);
                }
            }))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<SidebarEdge>, _, cx| {
                    let (least, most) = SIDEBAR_WIDTHS;
                    let now = event.event.position.x;
                    let wider = f32::from(now - std::mem::replace(&mut this.edge_at, now));
                    this.state.update(cx, |state, cx| {
                        state.sidebar_width = (state.sidebar_width + wider).clamp(least, most);
                        cx.notify();
                    });
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<PanelEdge>, window, cx| {
                    let now = event.event.position.x;
                    let narrower = f32::from(now - std::mem::replace(&mut this.edge_at, now));
                    let whole = f32::from(window.viewport_size().width);
                    this.state.update(cx, |state, cx| {
                        state.widen_panel(-narrower, whole, cx);
                    });
                }),
            )
            .children(glow)
            .child(
                nudged()
                    .flex()
                    .flex_col()
                    .child(title_bar)
                    .children(warning.flatten())
                    .children(update)
                    .child(below),
            )
            .children(afloat)
            .child(self.waiting.clone())
            .child(self.overlays.clone())
            .children(edges(window))
    }
}

/// How far into the window its edges can be dragged by.
const GRIP: f32 = 5.0;
const CORNER: f32 = 10.0;

/// The window's edges, to resize it by, where the system draws no frame.
pub fn edges(window: &Window) -> Vec<impl IntoElement> {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return Vec::new();
    };
    if window.is_maximized() || window.is_fullscreen() || !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let grip = |edge: ResizeEdge| {
        let place = div().absolute();
        let (along, corner) = (px(GRIP), px(CORNER));
        let (place, cursor) = match edge {
            ResizeEdge::Top => (
                place.top_0().left(corner).right(corner).h(along),
                CursorStyle::ResizeUpDown,
            ),
            ResizeEdge::Bottom => (
                place.bottom_0().left(corner).right(corner).h(along),
                CursorStyle::ResizeUpDown,
            ),
            ResizeEdge::Left => (
                place.left_0().top(corner).bottom(corner).w(along),
                CursorStyle::ResizeLeftRight,
            ),
            ResizeEdge::Right => (
                place.right_0().top(corner).bottom(corner).w(along),
                CursorStyle::ResizeLeftRight,
            ),
            ResizeEdge::TopLeft => (
                place.top_0().left_0().size(along),
                CursorStyle::ResizeUpLeftDownRight,
            ),
            ResizeEdge::BottomRight => (
                place.bottom_0().right_0().size(along),
                CursorStyle::ResizeUpLeftDownRight,
            ),
            ResizeEdge::TopRight => (
                place.top_0().right_0().size(along),
                CursorStyle::ResizeUpRightDownLeft,
            ),
            ResizeEdge::BottomLeft => (
                place.bottom_0().left_0().size(along),
                CursorStyle::ResizeUpRightDownLeft,
            ),
        };
        place
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
    };
    let free = [
        (ResizeEdge::Top, !tiling.top),
        (ResizeEdge::Bottom, !tiling.bottom),
        (ResizeEdge::Left, !tiling.left),
        (ResizeEdge::Right, !tiling.right),
        (ResizeEdge::TopLeft, !tiling.top && !tiling.left),
        (ResizeEdge::TopRight, !tiling.top && !tiling.right),
        (ResizeEdge::BottomLeft, !tiling.bottom && !tiling.left),
        (ResizeEdge::BottomRight, !tiling.bottom && !tiling.right),
    ];
    free.into_iter()
        .filter(|(_, free)| *free)
        .map(|(edge, _)| grip(edge))
        .collect()
}
