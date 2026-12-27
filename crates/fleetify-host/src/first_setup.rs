//! Runs the first set-up: writes what it says letter by letter, waits for the
//! user's answers and does what they ask for
//! (`onboarding/onboarding-chat.tsx`). An app only draws the [`Chat`].

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{config, installers, ollama, providers};
use fleetify_viewmodel::account::Account;
use fleetify_viewmodel::agents::models::Model;
use fleetify_viewmodel::agents::{AgentsVm, Kind};
use fleetify_viewmodel::first_setup::words::{self, Connected, SyncQuestion};
use fleetify_viewmodel::first_setup::{
    is_ready, pause_after, readout, Asks, Chat, Found, Mark, Message, Offered, Row, Stand, Way,
    BETWEEN, OFFERED,
};
use fleetify_viewmodel::github::{Cli, GitHub, Method};
use fleetify_viewmodel::settings::sign_in::{Phase, SignInKey};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{interval_at, sleep, timeout, Instant, Interval, MissedTickBehavior};

use crate::agent_setup::AgentSetup;
use crate::backend_ready::{wait_until_bound, BackendStart};
use crate::github::GitHubSetup;
use crate::load_agents;
use crate::telemetry::{choose_analytics, choose_cloud_sync};
use crate::ui_state::ThemeMode;

/// How long the rows show that they are looked at, however fast that goes.
const SHOWS_CHECK: Duration = Duration::from_millis(400);
/// The agents whose files can say that they are signed in when they no longer
/// are. They are tried first.
const TRIED: [&str; 2] = ["grok-build", "github-copilot"];
/// How long that may take before the files are believed.
const TRIES: Duration = Duration::from_secs(20);
const LOOKS_EVERY: Duration = Duration::from_secs(2);
const INSTALLS: Duration = Duration::from_secs(5 * 60);
const INSTALLS_OLLAMA: Duration = Duration::from_secs(10 * 60);
/// How much of what an installer says fits into a row.
const FITS: usize = 80;

const INSTALLING: &str = "Installing…";

/// What the user answers.
enum Answer {
    Providers(Vec<&'static Offered>),
    Checked,
    First(&'static Offered, Option<Model>),
    NoGitHub,
    Look(ThemeMode),
    Sync(bool),
    Analytics(bool),
}

/// What the set-up needs of the run and of who is signed in.
pub struct Needs {
    pub account: Account,
    pub client: Client,
    pub services: Arc<dyn DesktopHost>,
    pub agents: AgentsVm,
    pub setup: AgentSetup,
    pub github: GitHubSetup,
    pub started: watch::Receiver<BackendStart>,
    pub runtime: Handle,
}

/// The set-up that runs. Dropping it ends it.
pub struct FirstSetup {
    script: Script,
    answers: mpsc::UnboundedSender<Answer>,
    tasks: Mutex<Vec<AbortHandle>>,
}

/// What the tasks of the set-up share.
#[derive(Clone)]
struct Script(Arc<Kept>);

struct Kept {
    needs: Needs,
    chat: watch::Sender<Chat>,
    /// The user wants the message that is being written at once.
    hurry: Notify,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // What a panic left behind is still a whole value.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes that what `fits` was answered. `false` if that isn't asked for now.
fn take_answer(chat: &mut Chat, fits: impl Fn(&Asks) -> bool) -> bool {
    let asked = chat.messages.iter_mut().rev();
    let mut asked = asked.filter(|message| message.asks_now().is_some_and(&fits));
    let Some(Message::Said { is_answered, .. }) = asked.next() else {
        return false;
    };
    *is_answered = true;
    true
}

impl FirstSetup {
    /// Starts it.
    pub fn new(needs: Needs) -> Self {
        let script = Script(Arc::new(Kept {
            needs,
            chat: watch::Sender::default(),
            hurry: Notify::new(),
        }));
        let (answers, asked) = mpsc::unbounded_channel();
        let this = Self {
            script: script.clone(),
            answers,
            tasks: Mutex::default(),
        };
        this.spawn(script.clone().run(asked));
        this.spawn(script.follow_sign_ins());
        this
    }

    pub fn chat(&self) -> watch::Receiver<Chat> {
        self.script.0.chat.subscribe()
    }

    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let task = self.script.0.needs.runtime.spawn(work).abort_handle();
        let mut tasks = lock(&self.tasks);
        tasks.retain(|task| !task.is_finished());
        tasks.push(task);
    }

    /// Writes the rest of the message at once.
    pub fn finish_writing(&self) {
        self.script.0.hurry.notify_waiters();
    }

    /// Takes `answer`, if it is what `fits` is asked for now. It is asked for
    /// only once.
    fn answer(&self, fits: impl Fn(&Asks) -> bool, answer: Answer) {
        let is_asked = self
            .script
            .0
            .chat
            .send_if_modified(|chat| take_answer(chat, &fits));
        if is_asked {
            // It is listened to for as long as something is asked.
            let _ = self.answers.send(answer);
        }
    }

    /// The agents and providers to use, by their IDs.
    pub fn pick(&self, ids: impl Fn(&str) -> bool) {
        let picked = OFFERED.iter().filter(|one| ids(one.id)).collect();
        self.answer(|asks| *asks == Asks::Providers, Answer::Providers(picked));
    }

    /// Goes on from how they stand.
    pub fn go_on(&self) {
        self.answer(|asks| *asks == Asks::Check, Answer::Checked);
    }

    /// The one to use first.
    pub fn pick_first(&self, of: &'static Offered, model: Option<Model>) {
        self.answer(|asks| *asks == Asks::First, Answer::First(of, model));
    }

    pub fn pick_look(&self, mode: ThemeMode) {
        self.answer(|asks| *asks == Asks::Look, Answer::Look(mode));
    }

    /// Whether to turn on what is asked for.
    pub fn consent(&self, to: &Asks, is_on: bool) {
        let answer = match to {
            Asks::Sync(_) => Answer::Sync(is_on),
            Asks::Analytics => Answer::Analytics(is_on),
            _ => return,
        };
        self.answer(|asks| asks == to, answer);
    }

    /// Goes on without GitHub.
    pub fn skip_github(&self) {
        self.answer(|asks| *asks == Asks::GitHub, Answer::NoGitHub);
    }
}

impl Drop for FirstSetup {
    fn drop(&mut self) {
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
    }
}

/// What the script goes by.
impl Script {
    async fn run(self, mut answers: mpsc::UnboundedReceiver<Answer>) {
        let needs = &self.0.needs;
        let name = needs.account.own_name.clone().unwrap_or_default();
        let name = words::first_name(&name);
        needs.github.look();
        // What goes on beside the chat, for as long as that does.
        let mut beside = JoinSet::new();
        let script = self.clone();
        let looks = beside.spawn(async move {
            let found = script.look(false).await;
            script.change(|chat| chat.found = found);
        });

        self.say(words::welcome(name), None).await;
        self.say(words::ABOUT, None).await;
        self.say(words::PICK, Some(Asks::Providers)).await;
        let Some(Answer::Providers(picked)) = answers.recv().await else {
            return;
        };
        looks.abort();
        self.answered(words::picked(&picked));
        self.change(|chat| {
            let rows = picked.iter().map(|&of| Row {
                of,
                stand: Stand::running("Verifying…"),
                is_verifying: true,
            });
            chat.rows = rows.collect();
        });
        self.use_only(&picked).await;
        let ((), found, python) = tokio::join!(
            self.say(words::verifying(&picked), Some(Asks::Check)),
            self.look(false),
            installers::check_python_runtime(),
        );
        self.change(|chat| {
            chat.found.clone_from(&found);
            chat.has_python = python["installed"] == true;
        });
        for &of in &picked {
            beside.spawn(self.clone().verify(of, found.clone()));
        }
        let Some(Answer::Checked) = answers.recv().await else {
            return;
        };

        // Something may have been installed or signed in to meanwhile.
        let found = self.look(true).await.or(found);
        self.change(|chat| chat.found = found);
        let (says, ready) = {
            let chat = self.0.chat.borrow();
            let (found, set_up) = (chat.found.as_deref(), &chat.set_up);
            let ready = picked.iter().copied();
            let ready: Vec<_> = ready.filter(|of| is_ready(of, found, set_up)).collect();
            (readout(&picked, found, set_up), ready)
        };
        self.change(|chat| chat.ready.clone_from(&ready));
        let agents = needs.agents.clone();
        beside.spawn(async move { agents.discover("").await });
        self.say(says, None).await;
        match *ready {
            [] => {}
            [only] => {
                let model = self.models_of(only.id).into_iter().next();
                self.use_first(only, model.as_ref()).await;
            }
            _ => {
                self.say(words::WHICH_FIRST, Some(Asks::First)).await;
                let Some(Answer::First(of, model)) = answers.recv().await else {
                    return;
                };
                let says = model.as_ref().map(|model| &*model.label);
                self.answered(words::first(of, says));
                self.use_first(of, model.as_ref()).await;
                self.say(words::locked_in(of, says), None).await;
            }
        }

        let mut github = needs.github.shown();
        let (cli, before) = {
            let shown = github.borrow_and_update();
            (shown.cli.clone(), shown.sign_ins)
        };
        let known = match &cli {
            Cli::SignedIn(login) => Some(&**login),
            _ => None,
        };
        self.say(words::github(known), Some(Asks::GitHub)).await;
        let connected = tokio::select! {
            answer = answers.recv() => match answer {
                Some(Answer::NoGitHub) => {
                    // An earlier set-up that wasn't finished may have connected it.
                    needs.github.put_off();
                    None
                }
                _ => return,
            },
            shown = github.wait_for(|shown| shown.sign_ins != before) => {
                let Ok(shown) = shown else { return };
                shown.choice.method.map(|by| Connected {
                    by,
                    login: shown.identity().map(|who| who.login().to_owned()),
                })
            }
        };
        self.change(|chat| {
            take_answer(chat, |asks| *asks == Asks::GitHub);
        });
        let (user, says) = words::github_answered(connected.as_ref());
        self.change(|chat| chat.github = Some(connected));
        self.answered(user);
        self.say(says, None).await;

        self.say(words::look(name), Some(Asks::Look)).await;
        let Some(Answer::Look(mode)) = answers.recv().await else {
            return;
        };
        self.answered(match mode {
            ThemeMode::System => "System theme",
            ThemeMode::Dark => "Dark theme",
            ThemeMode::Light => "Light theme",
        });

        let dir = self.dir();
        let question = SyncQuestion::new(config::saved_cloud_choice(&dir));
        let choices = question.choices;
        let says = words::sync(name, &question);
        self.say(says, Some(Asks::Sync(question))).await;
        let Some(Answer::Sync(is_on)) = answers.recv().await else {
            return;
        };
        self.consented(&choices, is_on);
        let saved = choose_cloud_sync(&dir, is_on).await;
        self.report(saved).await;
        self.say(words::sync_answered(is_on), None).await;

        self.say(words::ANALYTICS, Some(Asks::Analytics)).await;
        let Some(Answer::Analytics(is_on)) = answers.recv().await else {
            return;
        };
        self.consented(&words::ANALYTICS_CHOICES, is_on);
        let saved = choose_analytics(&dir, is_on);
        self.report(saved).await;
        self.say(words::analytics_answered(is_on), None).await;
        self.say(words::all_done(name), None).await;
        self.change(|chat| chat.is_done = true);
    }

    fn change(&self, change: impl FnOnce(&mut Chat)) {
        self.0.chat.send_modify(change);
    }

    /// Without a data folder, the working directory keeps the settings.
    fn dir(&self) -> PathBuf {
        let dir = self.0.needs.services.data_dir();
        dir.unwrap_or_else(|| PathBuf::from("."))
    }

    /// Writes a message, letter by letter. Done a moment after its end.
    async fn say(&self, text: impl Into<Arc<str>>, asks: Option<Asks>) {
        let text: Arc<str> = text.into();
        let nth = self.0.chat.borrow().messages.len();
        self.change(|chat| {
            chat.messages.push(Message::Said {
                text: text.clone(),
                written: Some(0),
                asks,
                is_answered: false,
            });
        });
        let write = |to: Option<usize>| {
            self.change(|chat| {
                if let Some(Message::Said { written, .. }) = chat.messages.get_mut(nth) {
                    *written = to;
                }
            });
        };
        let hurried = self.0.hurry.notified();
        let writes = async {
            sleep(BETWEEN).await;
            for (at, letter) in text.char_indices() {
                let end = at + letter.len_utf8();
                if end < text.len() {
                    write(Some(end));
                    sleep(pause_after(letter)).await;
                }
            }
        };
        tokio::select! {
            () = writes => {}
            () = hurried => {}
        }
        write(None);
        sleep(BETWEEN).await;
    }

    fn answered(&self, says: impl Into<Arc<str>>) {
        let says = Message::Answered(says.into());
        self.change(|chat| chat.messages.push(says));
    }

    fn consented(&self, choices: &[words::Choice], is_on: bool) {
        let choice = choices.iter().find(|choice| choice.is_on == is_on);
        self.answered(choice.map_or("", |choice| choice.says));
    }

    /// Says so if a choice about the privacy couldn't be saved.
    async fn report(&self, saved: Result<(), String>) {
        if let Err(error) = saved {
            self.say(words::not_saved(&error), None).await;
        }
    }

    /// Looks what there is on this computer. `None` if nobody can say.
    async fn look(&self, anew: bool) -> Option<Arc<Found>> {
        let Needs {
            client, started, ..
        } = &self.0.needs;
        wait_until_bound(started.clone()).await;
        let (agents, others) = tokio::join!(client.scan_agents(anew), client.find_providers(anew));
        match (agents, others) {
            (Ok(agents), Ok(others)) => Some(Arc::new(Found { agents, others })),
            (Err(error), _) | (_, Err(error)) => {
                tracing::warn!(%error, "the agents and providers couldn't be looked for");
                None
            }
        }
    }

    /// Has the app use those that were `picked`, and no others.
    async fn use_only(&self, picked: &[&'static Offered]) {
        let needs = &self.0.needs;
        self.reload().await;
        let lineup = needs.agents.lineup().snapshot();
        let is_picked = |id: &str| picked.iter().any(|of| of.id == id);
        let connected: HashMap<_, _> = lineup
            .agents
            .iter()
            .map(|agent| (agent.spec.id.clone(), is_picked(&agent.spec.id)))
            .collect();
        let agents = lineup.agents.iter();
        let agents =
            agents.filter(|agent| agent.spec.kind == Kind::Cli && is_picked(&agent.spec.id));
        let agents = agents.map(|agent| agent.spec.id.clone()).collect();
        let answer = providers::set_connected_bulk(&*needs.services, connected, Some(agents)).await;
        // The user can still say so in the settings.
        noted(&answer, "the agents to use couldn't be saved");
        self.reload().await;
    }

    /// Reads the agents again.
    async fn reload(&self) {
        let needs = &self.0.needs;
        load_agents(&*needs.services, &needs.agents).await;
    }

    fn models_of(&self, id: &str) -> Vec<Model> {
        self.0.needs.agents.lineup().snapshot().models_of(id)
    }

    /// Has new sessions run on `of`.
    async fn use_first(&self, of: &Offered, model: Option<&Model>) {
        let needs = &self.0.needs;
        let model = model.map(|model| model.id.clone());
        let answer = providers::set_default(&*needs.services, of.id.to_owned(), model).await;
        noted(&answer, "the agent to use first couldn't be saved");
        self.reload().await;
    }

    /// Shows how `of` stands from now on.
    fn stands(&self, of: &Offered, stand: Stand) {
        self.change(|chat| {
            if let Some(row) = chat.rows.iter_mut().find(|row| row.of == of) {
                row.stand = stand;
                row.is_verifying = false;
            }
        });
    }

    async fn verify(self, of: &'static Offered, found: Option<Arc<Found>>) {
        sleep(SHOWS_CHECK).await;
        let mut stand = Stand::of(of, found.as_deref());
        if stand.mark == Mark::Good && TRIED.contains(&of.id) {
            let tried = self.0.needs.client.try_agent(of.id);
            if timeout(TRIES, tried).await.is_ok() {
                if let Some(found) = self.look(false).await {
                    stand = Stand::of(of, Some(&found));
                }
            }
        }
        self.stands(of, stand);
    }

    /// Shows those as ready that were signed in to.
    async fn follow_sign_ins(self) {
        let mut sign_ins = self.0.needs.setup.sign_ins();
        while sign_ins.changed().await.is_ok() {
            let done: Vec<_> = {
                let all = sign_ins.borrow_and_update();
                let done = all
                    .iter()
                    .filter(|(_, sign_in)| sign_in.phase == Phase::Done);
                let own = done.filter(|(key, _)| key.account.is_none());
                own.map(|(key, _)| key.agent.clone()).collect()
            };
            self.0.chat.send_if_modified(|chat| {
                let mut is_new = false;
                for row in &mut chat.rows {
                    if row.stand != Stand::ready() && done.iter().any(|id| id == row.of.id) {
                        row.stand = Stand::ready();
                        row.is_verifying = false;
                        is_new = true;
                    }
                }
                is_new
            });
        }
    }

    /// Shows that `of` is being installed. `false` if it is already.
    fn installs(&self, of: &Offered, says: &str) -> bool {
        self.0.chat.send_if_modified(|chat| {
            let row = chat.rows.iter_mut().find(|row| row.of == of);
            let Some(row) = row.filter(|row| row.stand.mark == Mark::Bad) else {
                return false;
            };
            row.stand = Stand::running(says);
            true
        })
    }

    /// Installs a program. The installer may still hold on after its work is
    /// done, so it is also looked for.
    async fn install(self, of: &'static Offered) {
        if !self.installs(of, INSTALLING) {
            return;
        }
        // In a task of its own: an installer that is stopped halfway leaves
        // half a program behind.
        let runtime = &self.0.needs.runtime;
        let mut installer = runtime.spawn(installers::install_provider(of.id.to_owned()));
        let mut looks = every(LOOKS_EVERY);
        let mut time_is_up = std::pin::pin!(sleep(INSTALLS));
        let found = loop {
            tokio::select! {
                done = &mut installer => {
                    let answer = done.unwrap_or_default();
                    if answer["success"] != true {
                        let why = first_line(&answer, "Install failed");
                        return self.stands(of, Stand::new(Mark::Bad, why));
                    }
                    break self.look(true).await;
                }
                _ = looks.tick() => {
                    let found = self.look(false).await;
                    if found.as_ref().is_some_and(|found| found.has(of)) {
                        break found;
                    }
                }
                () = &mut time_is_up => {
                    let why = "Install took too long — try again or use Settings";
                    return self.stands(of, Stand::new(Mark::Bad, why));
                }
            }
        };
        let stand = if found.is_some() {
            Stand::of(of, found.as_deref())
        } else {
            Stand::new(Mark::Open, "Sign-in needed")
        };
        self.finds(found);
        self.stands(of, stand);
    }

    /// Takes what a later look found.
    fn finds(&self, found: Option<Arc<Found>>) {
        if found.is_some() {
            self.change(|chat| chat.found = found);
        }
    }

    /// Installs Ollama, and waits for it to run.
    async fn install_ollama(self, of: &'static Offered) {
        if !self.installs(of, "Installing Ollama…") {
            return;
        }
        let runtime = &self.0.needs.runtime;
        let mut installer = Some(runtime.spawn(installers::install_ollama()));
        let mut looks = every(LOOKS_EVERY);
        let mut time_is_up = std::pin::pin!(sleep(INSTALLS_OLLAMA));
        loop {
            tokio::select! {
                answer = async {
                    match &mut installer {
                        Some(installer) => installer.await.unwrap_or_default(),
                        None => std::future::pending().await,
                    }
                } => {
                    installer = None;
                    self.stands(of, if answer["ok"] == true {
                        Stand::running("Starting Ollama…")
                    } else {
                        // It opened the page to download it from.
                        Stand::new(Mark::Open, "Finish install in your browser…")
                    });
                }
                _ = looks.tick() => {
                    let found = self.look(false).await;
                    if found.as_ref().is_some_and(|found| found.others.ollama.running) {
                        let stand = Stand::of(of, found.as_deref());
                        self.finds(found);
                        return self.stands(of, stand);
                    }
                }
                () = &mut time_is_up => {
                    let why = "Install took too long — finish from ollama.com/download";
                    return self.stands(of, Stand::new(Mark::Bad, why));
                }
            }
        }
    }

    /// Notes that `of` was given what it needs.
    fn is_set_up(&self, of: &'static Offered, stand: Stand) {
        self.change(|chat| {
            chat.set_up.insert(of.id);
        });
        self.stands(of, stand);
    }

    async fn save_key(
        self,
        of: &'static Offered,
        key: String,
        account: Option<String>,
    ) -> Result<(), String> {
        let services = self.0.needs.services.clone();
        let id = of.id.to_owned();
        let saved = providers::set_key(&*services, id.clone(), key.clone()).await;
        done(&saved, "Save failed")?;
        if let Some(account) = account {
            let saved = providers::set_cloudflare_account_id(&*services, account).await;
            done(&saved, "Couldn't save the account id")?;
        }
        let tried = providers::test_connection(&*services, id, key).await;
        let stand = if tried["ok"] == true {
            // Some list what they have to anyone, and nothing with a bad key.
            if tried["model_count"].as_u64().is_none_or(|count| count == 0) {
                return Err(
                    "Saved, but the provider didn't list any models — usually a sign the \
                            key was rejected. Double-check and try again."
                        .to_owned(),
                );
            }
            Stand::ready()
        } else if tried["code"] == "AUTH" {
            return Err(why(&tried, "Key rejected by the provider"));
        } else {
            // It couldn't be reached. The key may well be good.
            Stand::new(Mark::Open, "Saved, untested")
        };
        self.is_set_up(of, stand);
        self.reload().await;
        Ok(())
    }

    async fn save_address(self, of: &'static Offered, address: String) -> Result<(), String> {
        let services = self.0.needs.services.clone();
        let saved = ollama::set_base_url(&*services, address.clone()).await;
        done(&saved, "Save failed")?;
        let answer = ollama::probe(&*services, Some(address)).await;
        done(&answer, "Saved, but couldn't reach the daemon")?;
        if answer["running"] != true {
            return Err("Saved, but the daemon didn't answer at that URL".to_owned());
        }
        self.is_set_up(of, Stand::ready());
        self.reload().await;
        Ok(())
    }

    async fn check_sign_in(self, of: &'static Offered) -> bool {
        let answer = self.0.needs.client.agent_sign_in(of.id, None).await;
        let is_signed_in = match answer {
            Ok(answer) => answer.authenticated,
            Err(_) => {
                let found = self.look(false).await;
                found.is_some_and(|found| {
                    let agent = found.agents.get(of.id);
                    agent.is_some_and(|agent| agent.authenticated)
                })
            }
        };
        if is_signed_in {
            self.stands(of, Stand::ready());
        }
        is_signed_in
    }
}

/// What the user does about those they picked, and about GitHub.
impl FirstSetup {
    /// Installs a program, or the package of Python's.
    pub fn install(&self, of: &'static Offered) {
        let script = self.script.clone();
        if of.way == Way::Ollama {
            self.spawn(script.install_ollama(of));
        } else {
            self.spawn(script.install(of));
        }
    }

    /// Signs the user in to an agent, in the browser.
    pub fn sign_in(&self, of: &'static Offered) {
        self.script.0.needs.setup.sign_in(sign_in_of(of));
    }

    /// Whether the user has signed in to `of` in a terminal.
    pub fn check_sign_in(&self, of: &'static Offered) -> impl Future<Output = bool> + Send {
        self.script.clone().check_sign_in(of)
    }

    /// Saves `key`, with the ID of the account that it goes with, and tries it.
    /// Gives why it can't be used.
    pub fn save_key(
        &self,
        of: &'static Offered,
        key: String,
        account: Option<String>,
    ) -> impl Future<Output = Result<(), String>> + Send {
        self.script.clone().save_key(of, key, account)
    }

    /// The saved key of `of` as it may be shown.
    pub fn key_preview(&self, of: &'static Offered) -> impl Future<Output = Option<String>> + Send {
        async move {
            let answer = providers::get_key_preview(of.id.to_owned()).await;
            answer["preview"].as_str().map(str::to_owned)
        }
    }

    /// Saves where Ollama runs, and looks whether it does. Gives why not.
    pub fn save_address(
        &self,
        of: &'static Offered,
        address: String,
    ) -> impl Future<Output = Result<(), String>> + Send {
        self.script.clone().save_address(of, address)
    }

    /// Signs the user in to GitHub. The chat goes on once that is done.
    pub fn connect_github(&self, by: Method) {
        let github = &self.script.0.needs.github;
        github.connect(by);
    }

    pub fn github(&self) -> watch::Receiver<GitHub> {
        self.script.0.needs.github.shown()
    }

    pub fn stop_connecting_github(&self) {
        self.script.0.needs.github.cancel();
    }

    /// Keeps the set-up from coming again.
    pub fn finish(&self) {
        let dir = self.script.0.needs.services.data_dir();
        if let Some(Err(error)) = dir.map(|dir| config::save_intro_done(&dir)) {
            tracing::warn!(error, "the first set-up will come again");
        }
    }
}

fn every(period: Duration) -> Interval {
    let mut ticks = interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticks
}

fn why(answer: &Value, otherwise: &str) -> String {
    let why = answer["error"].as_str().filter(|why| !why.is_empty());
    why.unwrap_or(otherwise).to_owned()
}

/// As much of why it failed as fits into a row.
fn first_line(answer: &Value, otherwise: &str) -> String {
    let why = why(answer, otherwise);
    why.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(FITS)
        .collect()
}

fn done(answer: &Value, otherwise: &str) -> Result<(), String> {
    if answer["ok"] == true {
        Ok(())
    } else {
        Err(why(answer, otherwise))
    }
}

/// Logs that something wasn't saved.
fn noted(answer: &Value, what: &str) {
    if let Err(error) = done(answer, "") {
        tracing::warn!(error, "{what}");
    }
}

/// The sign-in of `of` itself, not of an account that was added.
pub fn sign_in_of(of: &Offered) -> SignInKey {
    SignInKey {
        agent: of.id.to_owned(),
        account: None,
    }
}
