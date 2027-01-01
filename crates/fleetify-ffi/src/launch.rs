//! The app before and between its users: booting the core, finding out who is
//! signed in, and signing in and out.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use fleetify_desktop::auth::is_no_auth;
use fleetify_desktop::config::{self, Switch};
use fleetify_desktop::events::EventSink;
use fleetify_desktop::ollama;
use fleetify_host::account::{SignInEvent as Told, Standing};
use fleetify_host::backend::AppParts;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::updates::UpdatesFrom;
use fleetify_host::{environment, failed_start, paths, BootError, Host, HostOptions, Link};
use fleetify_viewmodel::account::{
    self, Account, ACCEPTS, PROMISE, SIGNING_IN, SIGN_IN, WHAT_IT_DOES, WORKS_WITH,
};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, Notify};
use tokio::task::AbortHandle;

use crate::app_updates::AppUpdates;
use crate::core::{enter, Core, CoreError};
use crate::settings::ThemeMode;

/// Readies the process for the core. Call it first in `main`, before anything
/// starts a thread: it sets environment variables. It also has the process
/// ignore `SIGPIPE`, which would end the app when an agent ends too early.
///
/// A number is the exit code to end with at once: ssh had started the program
/// to ask for a password, and the running app has answered.
#[uniffi::export]
pub fn prepare_process() -> Option<i32> {
    fleetify_core::process::survive_broken_pipes();
    let answered = fleetify_backend::services::remote::askpass::run_if_requested();
    if answered.is_none() {
        #[cfg(debug_assertions)]
        use_development_home();
        environment::prepare();
    }
    answered
}

/// Gives a debug build that was started without a home, as Xcode starts it, the
/// one of development slot 0, that slot's port and no sign-in
/// (docs/native/adr/0003-process-model.md). What is set stays as it is.
#[cfg(debug_assertions)]
fn use_development_home() {
    if std::env::var_os("FLEETIFY_HOME").is_some_and(|home| !home.is_empty()) {
        return;
    }
    let home = fleetify_core::user_home().join(".fleetify-native-0");
    std::env::set_var("FLEETIFY_HOME", home);
    for (name, value) in [("FLEETIFY_BACKEND_PORT", "8865"), ("FLEETIFY_NOAUTH", "1")] {
        if std::env::var_os(name).is_none() {
            std::env::set_var(name, value);
        }
    }
}

/// What the process has of the core, whoever is signed in.
pub(crate) struct Boot {
    pub link: Link,
    pub remembered: UiStateStore,
    /// What the pulls of Ollama's models say.
    pub pulls: broadcast::Sender<Value>,
    /// Where the settings are.
    pub data_dir: PathBuf,
    /// The one names are sorted for.
    pub locale: String,
}

/// Boots the core with what the binary picked, `updates` among it: where the app's
/// own come from. `locale` (`tr-TR`) is the one names are sorted for. It returns without waiting for the backend, which
/// [`Core::ready`] does.
///
/// Swift doesn't see this one: the crate it links has a `boot` of its own that
/// passes the parts.
///
/// # Errors
///
/// When the app isn't installed and `FLEETIFY_HOME` isn't set, or the core can't
/// boot: another app runs on that home, and doesn't answer. Why is in the log as well.
/// [`CoreError::HandedOver`] is none: the app that runs shows itself, and this
/// process is to end.
pub fn boot(parts: AppParts, updates: UpdatesFrom, locale: &str) -> Result<Arc<Launch>, CoreError> {
    let not_booted = |why: &str| CoreError::NotBooted {
        reason: failed_start::note(why),
    };
    let folders = paths::folders().map_err(not_booted)?;
    let pulls = broadcast::Sender::new(PULL_EVENTS);
    let (tell, told) = mpsc::unbounded_channel();
    let events = AppEvents {
        pulls: pulls.clone(),
        sign_ins: tell,
    };
    let mut options = HostOptions::new(parts, Arc::new(events));
    options.data_dir = Some(folders.data.clone());
    options.log_dir = folders.log;
    options.updates = updates;
    let mut host = Host::boot(options).map_err(|error| match error {
        BootError::HandedOver => CoreError::HandedOver,
        error => not_booted(&error.to_string()),
    })?;
    let starts = host.starts();
    let link = host.link().clone();
    let remembered = UiStateStore::open(&folders.data, link.handle().clone());
    Ok(Arc::new(Launch {
        host: Mutex::new(Some(host)),
        boot: Boot {
            link,
            remembered,
            pulls,
            data_dir: folders.data,
            locale: locale.to_owned(),
        },
        told: tokio::sync::Mutex::new(told),
        starts: tokio::sync::Mutex::new(starts),
        closed: Notify::new(),
        asked: Mutex::default(),
        core: Mutex::default(),
    }))
}

/// The booted core. A process has one. End it with `shutdown`: a process that ends
/// without it counts as crashed.
#[derive(uniffi::Object)]
pub struct Launch {
    /// `None` once it was shut down.
    host: Mutex<Option<Host>>,
    boot: Boot,
    /// Held by whoever waits for the next one.
    told: tokio::sync::Mutex<mpsc::UnboundedReceiver<Told>>,
    /// Likewise.
    starts: tokio::sync::Mutex<Option<mpsc::UnboundedReceiver<Vec<String>>>>,
    closed: Notify,
    /// What asks the sign-in server now.
    asked: Mutex<Option<AbortHandle>>,
    /// What the user has who is signed in.
    core: Mutex<Weak<Core>>,
}

/// Who is there as the app starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LaunchFound {
    /// Somebody is signed in, or was the last time and the server can't be
    /// reached.
    Somebody,
    Nobody,
    /// A sign-in began meanwhile.
    Stopped,
}

/// What came of a sign-in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LaunchSignIn {
    Done,
    Failed { why: String },
}

/// What happens to the sign-in by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SignInEvent {
    /// The user is signed out: here, on another device, or by the server.
    SignedOut,
    /// The keychain didn't take it.
    NotKept,
}

/// A piece of what signing in accepts, and the page it leads to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WelcomeTerm {
    pub says: String,
    pub page: Option<String>,
}

/// What the sign-in screen says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WelcomeTexts {
    pub promise: String,
    pub what_it_does: String,
    pub sign_in: String,
    /// What the button says until the user is back from the browser.
    pub signing_in: String,
    /// Some of the agents that it works with.
    pub works_with: Vec<String>,
    pub accepts: Vec<WelcomeTerm>,
    /// What is said when the keychain didn't take the sign-in.
    pub not_kept: String,
}

#[uniffi::export]
pub fn welcome_texts() -> WelcomeTexts {
    let accepts = ACCEPTS.map(|(says, page)| WelcomeTerm {
        says: says.to_owned(),
        page: page.map(str::to_owned),
    });
    WelcomeTexts {
        promise: PROMISE.to_owned(),
        what_it_does: WHAT_IT_DOES.to_owned(),
        sign_in: SIGN_IN.to_owned(),
        signing_in: SIGNING_IN.to_owned(),
        works_with: WORKS_WITH.map(str::to_owned).into(),
        accepts: accepts.into(),
        not_kept: account::NOT_KEPT.to_owned(),
    }
}

#[uniffi::export]
impl Launch {
    /// Somebody was signed in the last time, so they most likely are.
    pub fn is_known(&self) -> bool {
        is_no_auth() || self.boot.remembered.get().account != Account::default()
    }

    pub fn theme(&self) -> ThemeMode {
        self.boot.remembered.get().theme.into()
    }

    /// Whether the app stays when its window is closed: it does until the
    /// settings say otherwise. Ask at each close.
    pub fn keeps_running(&self) -> bool {
        let settings = config::load_config_from(&self.boot.data_dir);
        config::switch_from(&settings, Switch::KeepRunning)
    }

    /// The app's own updates.
    pub fn updates(&self) -> Arc<AppUpdates> {
        Arc::new(AppUpdates::new(self.boot.link.updates().clone()))
    }

    /// Finds out who is signed in, which can take as long as the server does. The
    /// app can be entered where somebody is.
    pub async fn find_out(&self) -> LaunchFound {
        let link = self.boot.link.clone();
        let asked = self.boot.link.handle().spawn(async move {
            // The start hears of a sign-out itself.
            link.standing().await
        });
        *self.asked() = Some(asked.abort_handle());
        match asked.await {
            Ok(Standing::SignedIn(account)) => {
                self.remember(account);
                LaunchFound::Somebody
            }
            Ok(Standing::Unreachable) if self.is_known() => LaunchFound::Somebody,
            Ok(Standing::Unreachable) => LaunchFound::Nobody,
            Ok(Standing::SignedOut) => {
                self.forget();
                LaunchFound::Nobody
            }
            Err(error) if error.is_cancelled() => LaunchFound::Stopped,
            Err(error) => {
                tracing::error!(%error, "couldn't find out who is signed in");
                LaunchFound::Nobody
            }
        }
    }

    /// Has the user sign in, in the browser.
    pub async fn sign_in(&self) -> LaunchSignIn {
        // Two at once would each put its own tokens in place of the other's.
        if let Some(asked) = self.asked().take() {
            asked.abort();
        }
        let link = self.boot.link.clone();
        let asked = self
            .boot
            .link
            .handle()
            .spawn(async move { link.sign_in().await });
        let why = match asked.await {
            Ok(Ok(account)) => {
                self.remember(account);
                return LaunchSignIn::Done;
            }
            Ok(Err(why)) => why,
            Err(error) => {
                tracing::error!(%error, "the sign-in stopped");
                String::new()
            }
        };
        let why = if why.is_empty() {
            "Sign-in failed".to_owned()
        } else {
            why
        };
        LaunchSignIn::Failed { why }
    }

    /// Signs the user out. [`next_event`](Self::next_event) tells once they are.
    pub fn sign_out(&self) {
        // Without a sign-in there is nothing to sign out of.
        if !is_no_auth() {
            let link = self.boot.link.clone();
            let handle = self.boot.link.handle();
            handle.spawn(async move { link.sign_out().await });
        }
    }

    /// Makes what the app shows of the user who is signed in.
    pub fn enter(&self) -> Arc<Core> {
        let core = Arc::new(enter(&self.boot));
        let before = std::mem::replace(&mut *self.core(), Arc::downgrade(&core));
        rest(&before);
        core
    }

    /// Lets go of that: the user is signed out.
    pub fn leave(&self) {
        rest(&std::mem::take(&mut *self.core()));
        self.forget();
    }

    /// What happens to the sign-in next. Nothing once this is closed. One caller
    /// at a time.
    pub async fn next_event(&self) -> Option<SignInEvent> {
        let mut told = self.told.lock().await;
        let event = tokio::select! {
            () = self.closed.notified() => None,
            event = told.recv() => event,
        };
        Some(match event? {
            Told::SignedOut => SignInEvent::SignedOut,
            Told::NotKept => SignInEvent::NotKept,
        })
    }

    /// Waits until the app is started once more: its window is to show. False
    /// once the core ends.
    pub async fn next_start(&self) -> bool {
        match &mut *self.starts.lock().await {
            Some(starts) => starts.recv().await.is_some(),
            None => false,
        }
    }

    /// Ends the wait of whoever waits for the next event.
    pub fn close(&self) {
        self.closed.notify_one();
    }

    /// Ends the core as the app quits, and starts the version that an update has
    /// put in. It blocks, for 10 s at most, so it
    /// doesn't belong on the main thread. A second call does nothing.
    pub fn shutdown(&self) {
        // No routine begins while the backend ends.
        rest(&self.core());
        let host = self
            .host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(host) = host {
            host.shutdown();
        }
    }
}

fn rest(core: &Weak<Core>) {
    if let Some(core) = core.upgrade() {
        core.rest();
    }
}

impl Launch {
    fn asked(&self) -> MutexGuard<'_, Option<AbortHandle>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn core(&self) -> MutexGuard<'_, Weak<Core>> {
        self.core.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remember(&self, account: Account) {
        self.boot.remembered.update(|state| state.account = account);
    }

    fn forget(&self) {
        self.remember(Account::default());
    }
}

/// How many things the pulls of models can say before they are heard.
const PULL_EVENTS: usize = 1024;

/// Takes what the desktop services tell the app, and notes it. Only the names:
/// what comes with an event may be the user's own.
struct AppEvents {
    pulls: broadcast::Sender<Value>,
    sign_ins: mpsc::UnboundedSender<Told>,
}

impl EventSink for AppEvents {
    fn emit(&self, event: &str, payload: Value) {
        if event == ollama::PULL_PROGRESS {
            // Nobody listens while no window shows them.
            let _ = self.pulls.send(payload);
            return;
        }
        tracing::debug!(event, "app event");
        if event == Told::NAME {
            if let Some(event) = Told::read(&payload) {
                // Nobody listens once the app has quit.
                let _ = self.sign_ins.send(event);
            }
        }
    }
}
