//! What the parts of the window share: the sessions, where the user is, how
//! the window is set up, and who is signed in.

use std::collections::HashSet;

use fleetify_client::protocol::Session;
use fleetify_host::backend_ready::BackendStart;
use fleetify_host::ui_state::{FleetView, ThemeMode, UiStateStore};
use fleetify_viewmodel::navigation::{History, Location, Page};
use fleetify_viewmodel::observe::{Observable, Shown, Snapshot};
use fleetify_viewmodel::sessions::list::is_studio_tool;
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};
use gpui::{App, Context, Entity, Task, Window};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::overlays::Overlays;
use crate::theme::Picked;

/// The sidebar's width, and how far a drag can take it.
pub const SIDEBAR_WIDTH: f32 = 256.0;
pub const SIDEBAR_WIDTHS: (f32, f32) = (170.0, 360.0);

/// What the window is made from: the core's side of it.
pub struct Core {
    pub sessions: SessionListVm,
    pub started: watch::Receiver<BackendStart>,
    /// The core's threads, for what waits on the network, git or a file.
    pub runtime: Handle,
    pub remembered: UiStateStore,
}

/// Who is signed in, as the account row says it.
#[derive(Debug, Clone, Default)]
pub struct Account {
    name: Option<String>,
    pub email: Option<String>,
}

impl Account {
    fn from_user(user: &Value) -> Self {
        let text = |key: &str| user[key].as_str().map(str::to_owned);
        Self {
            name: text("name"),
            email: text("email"),
        }
    }

    pub fn name(&self) -> &str {
        match (&self.name, &self.email) {
            (Some(name), _) => name,
            (None, Some(email)) => email.split('@').next().unwrap_or(email),
            (None, None) => "User",
        }
    }

    /// The first letters of the name's first two words.
    pub fn initials(&self) -> String {
        let words = self.name().split_whitespace();
        let letters: String = words
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        if letters.is_empty() {
            "U".to_owned()
        } else {
            letters
        }
    }
}

/// The state behind the window. The views watch it.
pub struct AppState {
    pub vm: SessionListVm,
    pub runtime: Handle,
    pub remembered: UiStateStore,
    pub overlays: Entity<Overlays>,
    pub start: BackendStart,
    pub history: History,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub search_open: bool,
    pub account: Account,
    list: Shown<SessionList>,
    sessions: Shown<Sessions>,
    _tasks: [Task<()>; 4],
    /// The sessions that are being deleted, which can take git a while.
    pub deleting: HashSet<String>,
}

impl AppState {
    pub fn new(core: Core, overlays: Entity<Overlays>, cx: &mut Context<Self>) -> Self {
        let Core {
            sessions: vm,
            mut started,
            runtime,
            remembered,
        } = core;
        let start = started.borrow_and_update().clone();
        // These run on the window's thread and only wait there: what they wait
        // for is made on the core's.
        let tasks = [
            follow(vm.list().clone(), |this| &mut this.list, cx),
            follow(vm.sessions().clone(), |this| &mut this.sessions, cx),
            cx.spawn(async move |this, cx| {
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
            }),
            who_is_signed_in(&runtime, cx),
        ];
        Self {
            vm,
            runtime,
            remembered,
            overlays,
            start,
            history: History::new(Location::default()),
            sidebar_open: true,
            sidebar_width: SIDEBAR_WIDTH,
            search_open: false,
            account: Account::default(),
            list: Shown::default(),
            sessions: Shown::default(),
            _tasks: tasks,
            deleting: HashSet::new(),
        }
    }

    pub fn list(&self) -> &SessionList {
        &self.list.snapshot
    }

    pub fn session(&self, id: &str) -> Option<&Session> {
        let all = &self.sessions.snapshot.0;
        all.iter().find(|session| session.id == id).map(|s| &**s)
    }

    /// How many agents there are, whatever the list is searched for.
    pub fn agent_count(&self) -> usize {
        self.sessions
            .snapshot
            .0
            .iter()
            .filter(|session| {
                !is_studio_tool(&session.tool) && !self.list().options.hidden.contains(&session.id)
            })
            .count()
    }

    /// Whether one of the sessions works.
    pub fn is_fleet_working(&self) -> bool {
        let all = &self.sessions.snapshot.0;
        all.iter()
            .any(|session| matches!(&*session.status, "running" | "starting"))
    }

    pub fn fleet_view(&self) -> FleetView {
        self.remembered.get().fleet_view
    }

    /// Goes to a page.
    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.history.go_to(Location {
            page,
            session: None,
        });
        self.moved(cx);
    }

    /// Shows Fleet, the one way or the other.
    pub fn show_fleet(&mut self, view: FleetView, cx: &mut Context<Self>) {
        self.remembered.update(|state| state.fleet_view = view);
        self.show(Page::Fleet, cx);
        cx.notify();
    }

    /// Opens a session's chat.
    pub fn open_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.history.go_to(Location {
            page: Page::Fleet,
            session: Some(id.to_owned()),
        });
        self.moved(cx);
    }

    /// Leaves a session that is gone.
    pub fn leave_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.history.here().session.as_deref() == Some(id) {
            self.show(Page::Fleet, cx);
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let known = &self.sessions.snapshot.0;
        self.history
            .back(|id| known.iter().any(|session| session.id == id));
        self.moved(cx);
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        let known = &self.sessions.snapshot.0;
        self.history
            .forward(|id| known.iter().any(|session| session.id == id));
        self.moved(cx);
    }

    /// The session whose chat shows. One that is gone doesn't.
    pub fn open(&self) -> Option<&Session> {
        self.session(self.history.here().session.as_deref()?)
    }

    /// The page that shows, when no session does.
    pub fn page(&self) -> Option<Page> {
        self.open().is_none().then(|| self.history.here().page)
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        let open = self.history.here().session.clone();
        self.vm.set_open(open.into_iter().collect());
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    /// Opens the search field, in a sidebar that shows, or closes it.
    pub fn toggle_search(&mut self, cx: &mut Context<Self>) {
        let open = !self.search_open;
        self.sidebar_open |= open;
        self.set_search(open, cx);
    }

    pub fn set_search(&mut self, open: bool, cx: &mut Context<Self>) {
        self.search_open = open;
        if !open {
            self.vm.search("");
        }
        cx.notify();
    }

    pub fn set_theme(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        self.remembered.update(|state| state.theme = mode);
        cx.set_global(Picked(mode));
        window.refresh();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let done = self
            .runtime
            .spawn(fleetify_desktop::auth::sign_out_and_forget());
        cx.spawn(async move |this, cx| {
            let _ = done.await;
            let _ = this.update(cx, |this, cx| {
                this._tasks[3] = who_is_signed_in(&this.runtime.clone(), cx);
            });
        })
        .detach();
    }

    fn remember_list(&self) {
        let options = &self.list().options;
        if self.list().loaded {
            self.remembered
                .update(|state| state.set_list_options(options));
        }
    }
}

/// Says that a screen isn't in this app yet.
pub fn not_here_yet(state: &Entity<AppState>, what: &str, window: &mut Window, cx: &mut App) {
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| {
        overlays.tell(
            format!("{what} isn't here yet"),
            "This part of Fleetify hasn't moved to the native app so far.",
            window,
            cx,
        );
    });
}

fn who_is_signed_in(runtime: &Handle, cx: &mut Context<AppState>) -> Task<()> {
    let asked = runtime.spawn(fleetify_desktop::auth::get_state());
    cx.spawn(async move |this, cx| {
        let Ok(check) = asked.await else { return };
        let _ = this.update(cx, |this, cx| {
            this.account = Account::from_user(&check.state["user"]);
            cx.notify();
        });
    })
}

/// Keeps `shown` as `observed` is, until the state is gone.
fn follow<S: Snapshot + Default>(
    observed: Observable<S>,
    shown: fn(&mut AppState) -> &mut Shown<S>,
    cx: &mut Context<AppState>,
) -> Task<()> {
    cx.spawn(async move |this, cx| loop {
        let mut changes = observed.subscribe();
        loop {
            let Some(update) = changes.next().await else {
                return;
            };
            let kept = this.update(cx, |this, cx| {
                cx.notify();
                let kept = shown(this).update(update);
                this.remember_list();
                kept
            });
            match kept {
                Ok(Ok(())) => {}
                // An update was missed: a new subscription starts from the
                // whole.
                Ok(Err(_)) => break,
                Err(_) => return,
            }
        }
    })
}
