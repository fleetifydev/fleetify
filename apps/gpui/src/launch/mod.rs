//! Which screen the app is at: the splash until it is known who is signed in,
//! the sign-in screen, the first set-up, or the app itself for the user who is
//! signed in.
//!
//! What the app shows of a user is made as they sign in, and gone once they are
//! signed out.

mod backdrop;
mod banners;
mod drag;
mod notification_area;
mod setup;
mod spring;
mod stage;
pub mod sync_notice;
pub mod way_in;
mod welcome;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fleetify_desktop::auth::is_no_auth;
use fleetify_desktop::config::{is_intro_done, load_config_from};
use fleetify_desktop::updater::auto_updates_enabled;
use fleetify_host::account::{SignInEvent, Standing};
use fleetify_host::agent_setup::AgentSetup;
use fleetify_host::backend_ready::BackendStart;
use fleetify_host::github::GitHubSetup;
use fleetify_host::router_services::RouterServices;
use fleetify_host::routines::{Routines, Running};
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::updates::{Standing as UpdateStanding, Updates};
use fleetify_host::Link;
use fleetify_viewmodel::account::Account;
use gpui::{
    px, size, AppContext as _, Bounds, Context, SharedString, Task, Window, WindowBounds,
    WindowDecorations, WindowOptions,
};
use gpui_base::Root;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

pub use self::banners::{update, warning};
use self::notification_area::{keeps_running, Asked as AskedAtIcon, Icon};
use self::stage::Stage;
use self::way_in::CENTRES;
use crate::failed_start;
use crate::state::Core;

/// The window's size at the screens before the app, and at the app itself
/// (`MAIN_SIZE`).
const SMALL: (f32, f32) = (760.0, 740.0);
const MAIN: (f32, f32) = (1500.0, 960.0);

/// How long the splash waits to hear who is signed in. The answer still counts
/// when it comes later.
const ANSWERS: Duration = Duration::from_secs(10);
/// How long the app waits for the agents' models before it shows, so that they
/// are there the first time the user picks one.
const PREPARES: Duration = Duration::from_secs(8);
/// How long the sign-in screen takes to go.
const LEAVES: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Splash,
    /// The sign-in screen. It opens with the launch's motion as the app starts,
    /// and else fades in.
    Welcome {
        is_launch: bool,
    },
    /// The first set-up, for who hasn't been through it on this computer.
    SetUp,
    Main,
}

/// Where the window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    /// On the screen, or minimized.
    Shown,
    /// The user closed it, and Fleetify keeps running.
    Hidden,
    /// It took the place of one that was hidden, and hasn't been seen yet.
    Unseen,
}

/// What it is made from.
pub struct Parts {
    pub link: Link,
    pub remembered: UiStateStore,
    /// What the pulls of models say.
    pub pulls: broadcast::Sender<Value>,
    pub sign_ins: mpsc::UnboundedReceiver<SignInEvent>,
    /// Tells of each time that the app is started while it runs.
    pub starts: Option<mpsc::UnboundedReceiver<Vec<String>>>,
}

/// What was asked of the core. It ends with whoever waits for the answer.
struct Asked<T>(JoinHandle<T>);

impl<T> Drop for Asked<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct Launch {
    link: Link,
    remembered: UiStateStore,
    pulls: broadcast::Sender<Value>,
    screen: Screen,
    /// The size of the window, and how many there were: a new size takes a new
    /// window, since GPUI can't put an open one in the middle.
    size: (f32, f32),
    window: usize,
    view: View,
    /// In the notification area, on Windows.
    icon: Option<Icon>,
    /// What the app is made from for the user who signed in, until it is.
    ready: Option<Core>,
    /// Runs the user's routines.
    routines: Option<Running>,
    /// The browser is open for the sign-in, or the app is about to show.
    is_busy: bool,
    /// Why the last sign-in didn't work.
    error: Option<SharedString>,
    /// The sign-in screen goes.
    is_leaving: bool,
    /// The user goes into the app from the set-up.
    is_on_way_in: bool,
    /// The user answered whether their dashboard is kept up to date. It holds
    /// for as long as the app runs, also if it couldn't be saved.
    is_sync_answered: bool,
    /// The system's keychain didn't take the sign-in, and the user hasn't put
    /// that aside.
    is_not_kept: bool,
    /// How the app's own updates stand.
    pub updates: UpdateStanding,
    /// When the first window opened: the light behind the screens moves on from
    /// one to the next.
    since: Instant,
    /// Hears who is signed in as the app starts.
    starting: Task<()>,
    signing_in: Task<()>,
    /// Waits until the app can show.
    entering: Task<()>,
    _sign_ins: Task<()>,
}

/// The app's settings, as they are saved now.
fn settings(dir: Option<PathBuf>) -> Value {
    dir.map(|dir| load_config_from(&dir)).unwrap_or_default()
}

/// Whether somebody went through the first set-up on this computer.
fn is_set_up(link: &Link) -> bool {
    is_intro_done(&settings(link.services().data_dir()))
}

/// Adds the icon. Its menu has the update that is ready, for who has them come by
/// themselves.
fn add_icon(link: &Link, cx: &mut Context<Launch>) -> Option<Icon> {
    let (asks, mut asked) = mpsc::unbounded_channel();
    cx.spawn(async move |this, cx| {
        while let Some(asked) = asked.recv().await {
            let told = this.update(cx, |this, cx| match asked {
                AskedAtIcon::Open => this.come_forward(cx),
                AskedAtIcon::Restart => this.updater().restart(),
                AskedAtIcon::Quit => {
                    tracing::info!("quitting from the notification-area icon");
                    cx.quit();
                }
            });
            if told.is_err() {
                return;
            }
        }
    })
    .detach();
    cx.on_app_quit(|this, _| {
        if let Some(icon) = &this.icon {
            icon.leaves();
        }
        async {}
    })
    .detach();
    let (updates, dir) = (link.updates().standing(), link.services().data_dir());
    let asks = move |what| {
        // Nobody listens once the app has quit.
        let _ = asks.send(what);
    };
    Icon::add(asks, move || {
        let is_ready = updates.borrow().ready().is_some();
        is_ready && auto_updates_enabled(&settings(dir.clone()))
    })
}

impl Launch {
    /// Opens the window, and finds out who is signed in.
    pub fn new(parts: Parts, cx: &mut Context<Self>) -> Self {
        let Parts {
            link,
            remembered,
            pulls,
            mut sign_ins,
            starts,
        } = parts;
        if let Some(mut starts) = starts {
            cx.spawn(async move |this, cx| {
                while starts.recv().await.is_some() {
                    if this.update(cx, Self::come_forward).is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
        let mut changes = link.updates().standing();
        let standing = changes.borrow_and_update().clone();
        cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let updates = changes.borrow_and_update().clone();
                let told = this.update(cx, |this, cx| {
                    // The new version starts once this one is gone.
                    if updates.is_leaving {
                        cx.quit();
                    }
                    this.updates = updates;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
        // Somebody was signed in, so they most likely are.
        let is_known = is_no_auth() || remembered.get().account != Account::default();
        let is_next = is_known && is_set_up(&link);
        let sign_ins = cx.spawn(async move |this, cx| {
            while let Some(event) = sign_ins.recv().await {
                let told = this.update(cx, |this, cx| match event {
                    SignInEvent::SignedOut => this.signed_out(cx),
                    SignInEvent::NotKept => {
                        this.is_not_kept = true;
                        cx.notify();
                    }
                });
                if told.is_err() {
                    return;
                }
            }
        });
        let icon = add_icon(&link, cx);
        let mut launch = Self {
            link,
            remembered,
            pulls,
            screen: Screen::Splash,
            size: if is_next { MAIN } else { SMALL },
            window: 0,
            view: View::Shown,
            icon,
            ready: None,
            routines: None,
            is_busy: false,
            error: None,
            is_leaving: false,
            is_on_way_in: false,
            is_sync_answered: false,
            is_not_kept: false,
            updates: standing,
            since: Instant::now(),
            starting: Task::ready(()),
            signing_in: Task::ready(()),
            entering: Task::ready(()),
            _sign_ins: sign_ins,
        };
        launch.open_window(cx);
        launch.start(cx);
        launch
    }

    /// Finds out who is signed in, and goes on from there.
    fn start(&mut self, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let handle = self.link.handle();
        let mut asked = Asked(handle.spawn(async move { link.standing().await }));
        self.starting = cx.spawn(async move |this, cx| {
            let cap = cx.background_executor().timer(ANSWERS);
            let standing = tokio::select! {
                standing = &mut asked.0 => standing,
                () = cap => {
                    let _ = this.update(cx, |this, cx| this.welcome(true, cx));
                    (&mut asked.0).await
                }
            };
            let standing = standing.unwrap_or_else(|error| {
                tracing::error!(%error, "couldn't find out who is signed in");
                Standing::SignedOut
            });
            let _ = this.update(cx, |this, cx| {
                let last = this.remembered.get().account.clone();
                match standing {
                    Standing::SignedIn(account) => this.enter(account, cx),
                    Standing::Unreachable if last != Account::default() => this.enter(last, cx),
                    Standing::Unreachable => this.welcome(true, cx),
                    Standing::SignedOut => {
                        this.forget_account();
                        this.welcome(true, cx);
                    }
                }
            });
        });
    }

    /// Signs the user in with their browser.
    fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        // Two at once would each put its own tokens in place of the other's.
        self.starting = Task::ready(());
        self.is_busy = true;
        self.error = None;
        cx.notify();
        let link = self.link.clone();
        let handle = self.link.handle();
        let mut asked = Asked(handle.spawn(async move { link.sign_in().await }));
        self.signing_in = cx.spawn(async move |this, cx| {
            let answer = (&mut asked.0).await.unwrap_or_else(|error| {
                tracing::error!(%error, "the sign-in stopped");
                Err(String::new())
            });
            let _ = this.update(cx, |this, cx| match answer {
                Ok(account) => {
                    // The user closed the window on the way to the browser.
                    if this.view != View::Shown {
                        this.come_forward(cx);
                    }
                    this.enter(account, cx);
                }
                Err(why) => {
                    let why = if why.is_empty() {
                        "Sign-in failed".into()
                    } else {
                        why.into()
                    };
                    this.error = Some(why);
                    this.is_busy = false;
                    cx.notify();
                }
            });
        });
    }

    /// The app's own updates.
    pub fn updater(&self) -> Updates {
        self.link.updates().clone()
    }

    /// Signs the user out. The screen changes once that is done, as it does
    /// after a sign-out from another device.
    pub fn sign_out(&self) {
        // Without a sign-in there is nothing to sign out of.
        if !is_no_auth() {
            let link = self.link.clone();
            self.link
                .handle()
                .spawn(async move { link.sign_out().await });
        }
    }

    /// The user is signed in: gets the app ready for them, and shows it.
    fn enter(&mut self, account: Account, cx: &mut Context<Self>) {
        self.starting = Task::ready(());
        self.signing_in = Task::ready(());
        self.is_busy = true;
        self.error = None;
        self.remembered
            .update(|state| state.account = account.clone());
        let (link, remembered) = (&self.link, &self.remembered);
        let (client, runtime) = (link.client().clone(), link.handle().clone());
        let models = link.view_models("en-US", remembered.get().list_options());
        let routines = Routines::new(client.clone(), &models, remembered.clone(), runtime.clone());
        self.routines = Some(routines.start(link.started()));
        let mut prepared = models.prepared.clone();
        let mut started = link.started();
        self.ready = Some(Core {
            account,
            sessions: models.sessions,
            chats: models.chats,
            agents: models.agents,
            side_chats: models.side_chats,
            tasks: models.tasks,
            viewed: models.viewed,
            files: models.files,
            browser: models.browser,
            prepared: models.prepared,
            setup: AgentSetup::new(client.clone(), link.services(), runtime.clone()),
            routing: RouterServices::new(client.clone(), link.services(), runtime.clone()),
            github: GitHubSetup::new(
                client.clone(),
                link.services(),
                remembered.clone(),
                runtime.clone(),
            ),
            client,
            services: link.services(),
            routines,
            pulls: self.pulls.clone(),
            started: link.started(),
            runtime,
            remembered: remembered.clone(),
        });
        if !is_set_up(&self.link) {
            return self.begin_set_up(cx);
        }
        self.entering = cx.spawn(async move |this, cx| {
            let cap = cx.background_executor().timer(PREPARES);
            tokio::select! {
                _ = prepared.wait_for(|is_prepared| *is_prepared) => {}
                // Then the app says why.
                _ = started.wait_for(|start| matches!(start, BackendStart::Failed(_))) => {}
                () = cap => {}
            }
            let leaves = this.update(cx, |this, cx| {
                this.is_leaving = matches!(this.screen, Screen::Welcome { .. });
                cx.notify();
                this.is_leaving && !cx.reduce_motion()
            });
            if leaves.unwrap_or(false) {
                cx.background_executor().timer(LEAVES).await;
            }
            let _ = this.update(cx, |this, cx| this.show(Screen::Main, MAIN, cx));
        });
        cx.notify();
    }

    /// Shows the first set-up, which comes in while the sign-in screen goes.
    fn begin_set_up(&mut self, cx: &mut Context<Self>) {
        self.is_leaving = matches!(self.screen, Screen::Welcome { .. }) && !cx.reduce_motion();
        self.entering = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVES).await;
            let _ = this.update(cx, |this, cx| {
                this.is_leaving = false;
                cx.notify();
            });
        });
        self.show(Screen::SetUp, SMALL, cx);
    }

    /// The user went through the set-up: opens the app once that is out of view.
    fn set_up(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return self.show(Screen::Main, MAIN, cx);
        }
        self.is_on_way_in = true;
        self.entering = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CENTRES).await;
            let _ = this.update(cx, |this, cx| this.show(Screen::Main, MAIN, cx));
        });
        cx.notify();
    }

    /// The user is signed out: nothing of theirs stays.
    fn signed_out(&mut self, cx: &mut Context<Self>) {
        self.is_not_kept = false;
        let is_theirs = self.screen == Screen::Main || self.ready.is_some();
        // The start hears of it itself, and a sign-in that is under way goes on.
        if !is_theirs {
            return;
        }
        self.entering = Task::ready(());
        self.ready = None;
        self.routines = None;
        self.is_busy = false;
        self.is_leaving = false;
        self.is_on_way_in = false;
        self.error = None;
        self.forget_account();
        self.welcome(false, cx);
    }

    fn forget_account(&self) {
        self.remembered
            .update(|state| state.account = Account::default());
    }

    /// Shows the sign-in screen, unless it does already.
    fn welcome(&mut self, is_launch: bool, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Welcome { .. }) {
            self.show(Screen::Welcome { is_launch }, SMALL, cx);
        }
        cx.notify();
    }

    fn show(&mut self, screen: Screen, size: (f32, f32), cx: &mut Context<Self>) {
        self.screen = screen;
        if self.size != size {
            self.size = size;
            self.open_window(cx);
        }
        cx.notify();
    }

    /// Whether the window is to close, which ends the app. It only goes out of view
    /// while the app keeps running. Asked at each close, so that a change in the
    /// settings counts at the next one.
    pub fn closes(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(icon) = &self.icon else {
            return true;
        };
        let settings = settings(self.link.services().data_dir());
        let is_hidden = keeps_running(&settings, icon.is_there()) && icon.hide(window, cx);
        if is_hidden {
            self.view = View::Hidden;
        }
        !is_hidden
    }

    /// Whether closing the window can keep the app running. `None` where it never does.
    pub fn can_keep_running(&self) -> Option<bool> {
        self.icon.as_ref().map(Icon::is_there)
    }

    /// Shows the window, for who started the app again or clicked its icon.
    fn come_forward(&mut self, cx: &mut Context<Self>) {
        cx.activate(true);
        let view = std::mem::replace(&mut self.view, View::Shown);
        if let Some(window) = cx.windows().first() {
            let _ = window.update(cx, |_, window, cx| match (view, &self.icon) {
                (View::Hidden, Some(icon)) => icon.show(window, cx),
                // GPUI shows one that hasn't been seen.
                _ => window.activate_window(),
            });
        }
    }

    /// Opens a window for the screen, in the middle of the display that the last
    /// one is on, and closes that once it is there. It stays out of view if that is.
    fn open_window(&mut self, cx: &mut Context<Self>) {
        self.window += 1;
        let nth = self.window;
        let display = cx.windows().first().and_then(|window| {
            let display = window.update(cx, |_, window, cx| window.display(cx));
            display.ok().flatten().map(|display| display.id())
        });
        if self.view == View::Hidden {
            self.view = View::Unseen;
        }
        let (width, height) = self.size;
        let bounds = Bounds::centered(display, size(px(width), px(height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: display,
            show: self.view == View::Shown,
            // The app draws its own.
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            // By this the desktop finds the menu entry, and so the icon. It is what
            // 0.4.0 and earlier had, whose entries and pins are still there.
            app_id: Some("fleetify-app".to_owned()),
            ..WindowOptions::default()
        };
        let launch = cx.entity();
        let opened = cx.open_window(options, move |window, cx| {
            window.set_window_title("Fleetify");
            let closing = launch.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let closes = closing.update(cx, |launch, cx| launch.closes(window, cx));
                closes.unwrap_or(true)
            });
            let stage = cx.new(|cx| Stage::new(launch, nth, window, cx));
            cx.new(|cx| Root::new(stage, window, cx))
        });
        cx.spawn(async move |this, cx| {
            let opened = match opened.await {
                Ok(window) => {
                    failed_start::has_window();
                    window.window_id()
                }
                Err(error) => {
                    tracing::error!(error = format!("{error:#}"), "couldn't open the window");
                    failed_start::has_no_window(&error);
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let is_last = this.update(cx, |this, _| this.window == nth);
            if !is_last.unwrap_or(false) {
                return;
            }
            cx.update(|cx| {
                for window in cx.windows() {
                    if window.window_id() != opened {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                }
            });
        })
        .detach();
    }
}
