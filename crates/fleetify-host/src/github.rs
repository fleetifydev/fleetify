//! The user's GitHub sign-in: Fleetify's own link, or GitHub's CLI. One for the
//! whole app: a sign-in goes on when the dialog that started it closes
//! (`hooks/use-github-identity.ts`, `lib/github-connection.ts`).

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_backend::open_external::open_url;
use fleetify_client::Client;
use fleetify_desktop::events::EventSink;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{gh_login, git, github_link, integrations_cache};
use fleetify_viewmodel::github::{Attempt, Choice, Cli, GitHub, Installation, Link, Method};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{self, watch};
use tokio::task::AbortHandle;

use crate::ui_state::UiStateStore;

/// Cheap to clone.
#[derive(Clone)]
pub struct GitHubSetup {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    services: Arc<dyn DesktopHost>,
    runtime: Handle,
    remembered: UiStateStore,
    shown: watch::Sender<GitHub>,
    runs: Mutex<Runs>,
    /// Held while the link is being removed, for the next sign-in to wait.
    removal: sync::Mutex<()>,
    /// Held while the backend is told of the choice, so that the last one it
    /// hears is the last one made.
    telling: sync::Mutex<()>,
}

#[derive(Default)]
struct Runs {
    /// The sign-in that waits for the user.
    now: Option<AbortHandle>,
    /// How often one was started or stopped, or the user signed out: what was
    /// asked before that is no longer true.
    changes: u64,
    /// How often the CLI was looked at, or signed in to: what an earlier look
    /// finds is no longer true.
    looks: u64,
}

/// What a sign-in in the browser is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Account,
    /// One more organization for the account that is linked.
    Organization,
}

impl Wanted {
    /// What the link calls it.
    fn mode(self) -> &'static str {
        match self {
            Self::Account => "connect",
            Self::Organization => "install",
        }
    }
}

/// What a sign-in found: who is signed in now.
enum Found {
    Link(Link),
    /// GitHub's CLI, as it stands now.
    Cli(Cli),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // What a panic left behind is still a whole value.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl GitHubSetup {
    pub fn new(
        client: Client,
        services: Arc<dyn DesktopHost>,
        remembered: UiStateStore,
        runtime: Handle,
    ) -> Self {
        let shown = GitHub {
            choice: remembered.get().github,
            ..GitHub::default()
        };
        Self {
            kept: Arc::new(Kept {
                client,
                services,
                runtime,
                remembered,
                shown: watch::Sender::new(shown),
                runs: Mutex::default(),
                removal: sync::Mutex::default(),
                telling: sync::Mutex::default(),
            }),
        }
    }

    pub fn shown(&self) -> watch::Receiver<GitHub> {
        self.kept.shown.subscribe()
    }

    /// Looks who is signed in, and how GitHub's CLI stands. What an earlier
    /// attempt failed for is forgotten.
    pub fn look(&self) {
        let runs = lock(&self.kept.runs);
        let changes = runs.changes;
        if runs.now.is_none() {
            self.kept.shown.send_modify(|shown| shown.error = None);
        }
        drop(runs);
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let link = github_link::get_link().await;
            let link = link.map(|link| github_link::public_link(&link));
            let link = link.as_ref().and_then(Link::read);
            let is_linked = link.is_some();
            this.change(changes, |shown| shown.link = Some(link));
            if is_linked && this.kept.shown.borrow().choice.method == Some(Method::Oauth) {
                this.read_installations().await;
            }
        });
        self.look_at_cli();
    }

    /// Looks how GitHub's CLI stands. The user may have signed in to it, or out,
    /// in a terminal.
    fn look_at_cli(&self) {
        let nth = {
            let mut runs = lock(&self.kept.runs);
            runs.looks += 1;
            runs.looks
        };
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let found = |cli| {
                let runs = lock(&this.kept.runs);
                if runs.looks == nth {
                    this.kept.shown.send_modify(|shown| shown.cli = cli);
                }
            };
            if let Some(known) = integrations_cache::get_gh_cli() {
                found(Cli::read(&known));
            }
            found(look_at_cli().await);
        });
    }

    /// Changes what shows, unless something has happened since `changes`.
    fn change(&self, changes: u64, change: impl FnOnce(&mut GitHub)) {
        // Held until it is changed, so what is stopped stays so.
        let runs = lock(&self.kept.runs);
        if runs.changes == changes {
            self.kept.shown.send_modify(change);
        }
    }

    /// Asks which organizations the app is installed on. They may have changed
    /// on GitHub's own pages.
    async fn read_installations(&self) {
        let changes = lock(&self.kept.runs).changes;
        let answer = github_link::list_installations(&*self.kept.services).await;
        let all = Installation::read_all(&answer["installations"]);
        self.change(changes, |shown| {
            if let Some(Some(link)) = &mut shown.link {
                link.installations = all;
            }
        });
    }

    /// Signs the user in. The CLI needs nothing more where it already is.
    pub fn connect(&self, by: Method) {
        let known = self.kept.shown.borrow().cli.clone();
        match (by, known) {
            (Method::Oauth, _) => self.start(by, |this, id| this.link(id, Wanted::Account)),
            (Method::Cli, cli @ Cli::SignedIn(_)) => {
                let mut runs = lock(&self.kept.runs);
                if runs.now.is_none() {
                    runs.changes += 1;
                    self.settle(Found::Cli(cli));
                    drop(runs);
                    self.changed_later();
                }
            }
            (Method::Cli, _) => self.start(by, |this, id| this.sign_in_to_cli(id)),
        }
    }

    /// Has the user install the app on one more organization.
    pub fn add_organization(&self) {
        self.start(Method::Oauth, |this, id| {
            this.link(id, Wanted::Organization)
        });
    }

    /// Starts a sign-in, unless one waits already.
    fn start<F>(&self, by: Method, work: impl FnOnce(Self, u64) -> F)
    where
        F: Future<Output = Result<Found, Option<String>>> + Send + 'static,
    {
        let mut runs = lock(&self.kept.runs);
        if runs.now.is_some() {
            return;
        }
        runs.changes += 1;
        let id = runs.changes;
        self.kept.shown.send_modify(|shown| {
            shown.attempt = Some(Attempt::new(by));
            shown.error = None;
        });
        let work = work(self.clone(), id);
        let this = self.clone();
        let task = self.kept.runtime.spawn(async move {
            let found = work.await;
            this.finish(id, found).await;
        });
        runs.now = Some(task.abort_handle());
    }

    async fn finish(&self, id: u64, found: Result<Found, Option<String>>) {
        let is_linked = matches!(found, Ok(Found::Link(_)));
        {
            let mut runs = lock(&self.kept.runs);
            if runs.changes != id {
                // Stopped just as the link was saved. It would go on being used
                // with nothing to show for it.
                if is_linked && self.choice().method != Some(Method::Oauth) {
                    let this = self.clone();
                    self.kept.runtime.spawn(async move { this.unlink().await });
                }
                return;
            }
            runs.now = None;
            runs.changes += 1;
            match found {
                Ok(found) => {
                    if matches!(found, Found::Cli(_)) {
                        runs.looks += 1;
                    }
                    self.settle(found);
                }
                Err(why) => {
                    self.kept.shown.send_modify(|shown| {
                        shown.attempt = None;
                        shown.error = why;
                    });
                    return;
                }
            }
        }
        // From here on the sign-in can't be stopped any more.
        if is_linked {
            renew().await;
            tokio::join!(self.changed(), self.read_installations());
        } else {
            self.changed().await;
        }
    }

    /// Uses the sign-in that was found from now on.
    fn settle(&self, found: Found) {
        self.kept.shown.send_modify(|shown| {
            shown.attempt = None;
            shown.error = None;
            shown.sign_ins += 1;
            shown.choice.method = Some(match found {
                Found::Link(link) => {
                    shown.link = Some(Some(link));
                    Method::Oauth
                }
                Found::Cli(cli) => {
                    shown.cli = cli;
                    Method::Cli
                }
            });
        });
        self.remember();
    }

    /// Links the user's account in the browser.
    async fn link(self, id: u64, wanted: Wanted) -> Result<Found, Option<String>> {
        // A link that is still being removed would take this one with it.
        drop(self.kept.removal.lock().await);
        let hears = self.hears(id);
        // Without a data folder, the working directory keeps the device's ID.
        let dir = self.kept.services.data_dir();
        let dir = dir.unwrap_or_else(|| PathBuf::from("."));
        let answer = github_link::begin_oauth(&hears, &dir, wanted.mode()).await;
        if answer["ok"] != true {
            const FAILED: [&str; 2] = ["OAuth failed.", "Couldn't add organization."];
            let is_stopped = answer["code"] == "ABORTED";
            let why = why(&answer, FAILED[usize::from(wanted == Wanted::Organization)]);
            return Err((!is_stopped).then_some(why));
        }
        let link = Link::read(&answer["link"]);
        link.map(Found::Link)
            .ok_or_else(|| Some("GitHub didn't say who signed in.".to_owned()))
    }

    /// Signs the user in to GitHub's CLI, with a code that shows meanwhile.
    async fn sign_in_to_cli(self, id: u64) -> Result<Found, Option<String>> {
        let answer = gh_login::login_capture(Arc::new(self.hears(id))).await;
        if answer["ok"] != true {
            return Err(Some(why(&answer, "gh auth failed.")));
        }
        Ok(Found::Cli(look_at_cli().await))
    }

    fn hears(&self, id: u64) -> Hears {
        Hears {
            setup: self.clone(),
            id,
        }
    }

    /// Stops the sign-in that waits.
    pub fn cancel(&self) {
        let mut runs = lock(&self.kept.runs);
        self.stop(&mut runs);
        drop(runs);
        // It may have gone through just before.
        self.look_at_cli();
    }

    fn stop(&self, runs: &mut Runs) {
        // What the task holds goes with it: the CLI's process too.
        if let Some(task) = runs.now.take() {
            task.abort();
            runs.changes += 1;
            self.kept.shown.send_modify(|shown| shown.attempt = None);
        }
    }

    /// Stops using the sign-in. The CLI itself stays signed in.
    pub fn disconnect(&self) {
        let was = {
            let mut runs = lock(&self.kept.runs);
            self.stop(&mut runs);
            runs.changes += 1;
            let mut was = None;
            self.kept.shown.send_modify(|shown| {
                was = shown.choice.method.take();
                shown.error = None;
                if was == Some(Method::Oauth) {
                    shown.link = Some(None);
                }
            });
            self.remember();
            was
        };
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            if was == Some(Method::Oauth) {
                this.unlink().await;
            }
            this.changed().await;
        });
    }

    /// Uses no sign-in until the user picks one. The account stays linked.
    pub fn put_off(&self) {
        let runs = lock(&self.kept.runs);
        let was = self.choice().method;
        if runs.now.is_some() || was.is_none() {
            return;
        }
        self.kept
            .shown
            .send_modify(|shown| shown.choice.method = None);
        self.remember();
        drop(runs);
        self.changed_later();
    }

    /// Removes the link, and has nobody use it any more.
    async fn unlink(&self) {
        let _removal = self.kept.removal.lock().await;
        github_link::disconnect(&*self.kept.services).await;
        renew().await;
    }

    /// Pauses GitHub, or goes on with it.
    pub fn switch(&self, is_on: bool) {
        self.kept
            .shown
            .send_modify(|shown| shown.choice.is_on = is_on);
        self.remember();
        self.changed_later();
    }

    fn remember(&self) {
        let choice = self.choice();
        self.kept.remembered.update(|state| state.github = choice);
    }

    fn choice(&self) -> Choice {
        self.kept.shown.borrow().choice
    }

    fn changed_later(&self) {
        let this = self.clone();
        self.kept.runtime.spawn(async move { this.changed().await });
    }

    /// For whoever has something to do each time the choice has changed and the
    /// backend knows of it.
    pub fn told(&self) -> Told {
        let mut shown = self.shown();
        let told = shown.borrow_and_update().told;
        Told { shown, told }
    }

    /// Tells the backend that the choice changed, and then the app.
    async fn changed(&self) {
        self.tell().await;
        self.kept.shown.send_modify(|shown| shown.told += 1);
    }

    /// Tells the backend which sign-in to use. Done once it knows, or can't be
    /// told: it is told again with the next change, and when the app starts.
    pub async fn tell(&self) {
        let _telling = self.kept.telling.lock().await;
        let method = self.choice().in_use().map(Method::id);
        if let Err(error) = self.kept.client.set_github_method(method).await {
            tracing::warn!(%error, "the backend couldn't be told of the GitHub sign-in");
        }
    }
}

/// See [`GitHubSetup::told`].
pub struct Told {
    shown: watch::Receiver<GitHub>,
    told: usize,
}

impl Told {
    /// Returns once the choice has changed again. False if it can't any more.
    pub async fn next(&mut self) -> bool {
        while self.shown.changed().await.is_ok() {
            let now = self.shown.borrow_and_update().told;
            if std::mem::replace(&mut self.told, now) != now {
                return true;
            }
        }
        false
    }
}

/// Hands on what a sign-in tells, and takes note of what the user has to see.
struct Hears {
    setup: GitHubSetup,
    id: u64,
}

impl Hears {
    fn note(&self, note: impl FnOnce(&mut Attempt)) {
        self.setup.change(self.id, |shown| {
            if let Some(attempt) = &mut shown.attempt {
                note(attempt);
            }
        });
    }
}

impl EventSink for Hears {
    fn emit(&self, event: &str, payload: Value) {
        let said = |field: &str| payload[field].as_str().map(str::to_owned);
        match event {
            // The browser couldn't be opened.
            "github-link-browser-fallback" => self.note(|attempt| attempt.page = said("url")),
            "gh-auth-event" => {
                if let Some(code) = said("code") {
                    self.note(|attempt| attempt.code = Some(code));
                }
                if let Some(page) = said("url") {
                    self.note(|attempt| attempt.page = Some(page.clone()));
                    // It may take seconds to say how it went.
                    self.setup.kept.runtime.spawn_blocking(move || {
                        if let Err(error) = open_url(&page) {
                            tracing::warn!(%error, "GitHub's page couldn't be opened");
                        }
                    });
                }
            }
            _ => self.setup.kept.services.emit(event, payload),
        }
    }
}

/// Has the backend and git use the sign-in as it is now.
async fn renew() {
    github_link::push_clone_token().await;
    integrations_cache::invalidate_auth_method();
}

async fn look_at_cli() -> Cli {
    let found = git::has_gh_cli().await;
    let cli = Cli::read(&found);
    integrations_cache::set_gh_cli(found);
    cli
}

fn why(answer: &Value, otherwise: &str) -> String {
    let why = answer["error"].as_str().filter(|why| !why.is_empty());
    why.unwrap_or(otherwise).to_owned()
}
