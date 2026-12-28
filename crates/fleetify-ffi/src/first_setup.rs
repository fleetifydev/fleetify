//! The first set-up, a chat that asks the user what to use and how
//! (`onboarding/onboarding-chat.tsx`), and the question about the dashboard sync
//! for those who went through it before that was asked.

use std::sync::Arc;

use fleetify_content::links::ImagePolicy;
use fleetify_content::markdown::{Content, Kind};
use fleetify_desktop::config;
use fleetify_host::agent_setup::SignIns;
use fleetify_host::first_setup::{self as host, sign_in_of, Needs};
use fleetify_host::telemetry::choose_cloud_sync;
use fleetify_viewmodel::agents::models::Model;
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::first_setup as vm;
use fleetify_viewmodel::first_setup::words::{Choice, SyncQuestion, ANALYTICS_CHOICES};
use fleetify_viewmodel::first_setup::{offered, Asks, Chat, Does, Mark, Message, Offered, OFFERED};
use fleetify_viewmodel::github::GitHub;
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex, Notify};

use crate::github::{GitHubLook, GitHubMethod};
use crate::settings::providers::agents::{AgentKeyProvider, AgentLogin, AgentSignIn};
use crate::settings::ThemeMode;
use crate::Core;

/// A part of a line, all of it written the same way.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpWords {
    pub text: String,
    pub is_strong: bool,
    pub is_slanted: bool,
    pub is_code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpLine {
    pub words: Vec<SetUpWords>,
}

/// Shown on a button, and what pressing it means.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpChoice {
    pub says: String,
    pub is_on: bool,
}

impl From<Choice> for SetUpChoice {
    fn from(choice: Choice) -> Self {
        Self {
            says: choice.says.to_owned(),
            is_on: choice.is_on,
        }
    }
}

/// What a message asks the user for, below its text.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SetUpAsks {
    /// The agents and providers to use.
    Providers,
    /// To look at how those stand, and to go on.
    Check,
    /// The one to use first.
    First,
    GitHub,
    Look,
    /// Something about the user's privacy.
    Consent {
        choices: Vec<SetUpChoice>,
    },
}

impl From<&Asks> for SetUpAsks {
    fn from(asks: &Asks) -> Self {
        let consent = |choices: [Choice; 2]| Self::Consent {
            choices: choices.map(Into::into).into(),
        };
        match asks {
            Asks::Providers => Self::Providers,
            Asks::Check => Self::Check,
            Asks::First => Self::First,
            Asks::GitHub => Self::GitHub,
            Asks::Look => Self::Look,
            Asks::Sync(question) => consent(question.choices),
            Asks::Analytics => consent(ANALYTICS_CHOICES),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SetUpMessage {
    /// What the set-up says, as far as it is written.
    Said {
        lines: Vec<SetUpLine>,
        is_writing: bool,
        /// Only once all is written.
        asks: Option<SetUpAsks>,
        is_answered: bool,
    },
    /// What the user answered.
    Answered { text: String },
}

impl From<&Message> for SetUpMessage {
    fn from(message: &Message) -> Self {
        match message {
            Message::Answered(says) => Self::Answered {
                text: says.to_string(),
            },
            Message::Said {
                text,
                written,
                asks,
                is_answered,
            } => Self::Said {
                lines: lines(&text[..written.unwrap_or(text.len())]),
                is_writing: written.is_some(),
                asks: asks.as_ref().filter(|_| written.is_none()).map(Into::into),
                is_answered: *is_answered,
            },
        }
    }
}

/// Where an agent or provider is listed to pick from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SetUpSection {
    Installed,
    Installable,
    /// Those that take a key.
    Api,
}

/// One that the set-up offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpOffer {
    pub id: String,
    pub name: String,
    pub logo: String,
    pub about: String,
    pub section: SetUpSection,
}

impl SetUpOffer {
    fn of(one: &Offered, chat: &Chat) -> Self {
        let has = chat.found.as_ref().is_some_and(|found| found.has(one));
        Self {
            id: one.id.to_owned(),
            name: one.name.to_owned(),
            logo: one.logo.to_owned(),
            about: one.about.to_owned(),
            section: match one.is_program() {
                true if has => SetUpSection::Installed,
                true => SetUpSection::Installable,
                false => SetUpSection::Api,
            },
        }
    }
}

/// The mark before how one stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SetUpMark {
    /// It is its turn soon.
    Pending,
    Running,
    Good,
    /// There is something left to do.
    Open,
    Bad,
}

impl From<Mark> for SetUpMark {
    fn from(mark: Mark) -> Self {
        match mark {
            Mark::Pending => Self::Pending,
            Mark::Running => Self::Running,
            Mark::Good => Self::Good,
            Mark::Open => Self::Open,
            Mark::Bad => Self::Bad,
        }
    }
}

/// What the user can do about one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SetUpDoes {
    Nothing,
    Install,
    SignIn {
        by: AgentLogin,
    },
    /// Get Python first, which it runs on.
    GetPython,
    /// Install the package of Python's.
    SetUp,
    /// Give a key. It may have one.
    Key {
        has_key: bool,
    },
    /// Get Ollama, or say where it runs.
    Address {
        is_running: bool,
    },
}

impl From<Does> for SetUpDoes {
    fn from(does: Does) -> Self {
        match does {
            Does::Nothing => Self::Nothing,
            Does::Install => Self::Install,
            Does::SignIn(by) => Self::SignIn { by: by.into() },
            Does::GetPython => Self::GetPython,
            Does::SetUp => Self::SetUp,
            Does::Key { has_key } => Self::Key { has_key },
            Does::Address { is_running } => Self::Address { is_running },
        }
    }
}

/// One that the user picked, and how it stands on this computer.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct SetUpRow {
    pub id: String,
    pub name: String,
    pub logo: String,
    /// It is listed with the programs, and not with the keys.
    pub is_program: bool,
    /// It is still being looked at.
    pub is_verifying: bool,
    pub mark: SetUpMark,
    pub says: String,
    pub does: SetUpDoes,
    pub sign_in: Option<AgentSignIn>,
    /// The providers whose keys it takes.
    pub key_providers: Vec<AgentKeyProvider>,
    /// How to sign in to it in a terminal, and what to type there once it runs.
    pub login_command: String,
    pub typed_to_sign_in: Option<String>,
    /// What the button says that opens the field for its key, and what that says
    /// while it is empty.
    pub key_action: String,
    pub key_hint: String,
    /// Its key goes with the ID of an account.
    pub wants_account: bool,
    /// The page to get a key at, and the words that lead there.
    pub key_page: Option<String>,
    pub key_page_says: String,
}

impl SetUpRow {
    fn of(row: &vm::Row, chat: &Chat, sign_ins: &SignIns) -> Self {
        let of = row.of;
        let key = sign_in_of(of);
        let found = chat.found.as_ref();
        let agent = found.and_then(|found| found.agents.get(of.id));
        let providers = agent.map_or(&[][..], |agent| &agent.key_providers);
        let typed = fleetify_viewmodel::settings::providers::typed_to_sign_in(of.id);
        Self {
            id: of.id.to_owned(),
            name: of.name.to_owned(),
            logo: of.logo.to_owned(),
            is_program: of.is_program(),
            is_verifying: row.is_verifying,
            mark: row.stand.mark.into(),
            says: row.stand.says.clone(),
            does: chat.does(row).into(),
            sign_in: sign_ins
                .get(&key)
                .map(|sign_in| AgentSignIn::of(&key, sign_in)),
            key_providers: providers
                .iter()
                .map(|provider| AgentKeyProvider {
                    id: provider.id.clone(),
                    label: provider.label.clone(),
                })
                .collect(),
            login_command: agent
                .and_then(|agent| agent.login_hint.clone())
                .unwrap_or_default(),
            typed_to_sign_in: typed.map(str::to_owned),
            key_action: of.key_action().to_owned(),
            key_hint: of.key_hint(),
            wants_account: of.wants_account(),
            key_page: of.key_page().map(str::to_owned),
            key_page_says: of.key_page_says(),
        }
    }
}

/// One that can be used first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpAgent {
    pub id: String,
    pub name: String,
    pub logo: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpAgentModel {
    pub id: String,
    pub label: String,
    /// Its context window: `200K`, `1M`.
    pub window: Option<String>,
}

/// How the user answered to GitHub.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SetUpGitHub {
    /// Not yet.
    Open,
    Skipped,
    Connected {
        login: Option<String>,
    },
}

/// The set-up as it stands.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct SetUpChat {
    pub messages: Vec<SetUpMessage>,
    /// Those to pick from, while they are asked for.
    pub offers: Vec<SetUpOffer>,
    /// Those that the user picked.
    pub rows: Vec<SetUpRow>,
    /// The user went on from how those stand.
    pub is_checked: bool,
    /// Those that can be used, to pick the first one from.
    pub ready: Vec<SetUpAgent>,
    /// The sign-in to GitHub.
    pub git_hub: GitHubLook,
    pub git_hub_answer: SetUpGitHub,
    /// All is said, and the app can open.
    pub is_done: bool,
}

impl SetUpChat {
    fn of(chat: &Chat, sign_ins: &SignIns, git_hub: &GitHub) -> Self {
        let asked = chat.messages.last().and_then(Message::asks_now);
        let offers = OFFERED
            .iter()
            .filter(|_| asked == Some(&Asks::Providers))
            .map(|one| SetUpOffer::of(one, chat));
        let rows = chat.rows.iter();
        let ready = chat.ready.iter().map(|one| SetUpAgent {
            id: one.id.to_owned(),
            name: one.name.to_owned(),
            logo: one.logo.to_owned(),
        });
        Self {
            messages: chat.messages.iter().map(Into::into).collect(),
            offers: offers.collect(),
            rows: rows.map(|row| SetUpRow::of(row, chat, sign_ins)).collect(),
            is_checked: chat.messages.iter().any(|message| {
                matches!(
                    message,
                    Message::Said {
                        asks: Some(Asks::Check),
                        is_answered: true,
                        ..
                    }
                )
            }),
            ready: ready.collect(),
            git_hub: git_hub.into(),
            git_hub_answer: match &chat.github {
                None => SetUpGitHub::Open,
                Some(None) => SetUpGitHub::Skipped,
                Some(Some(connected)) => SetUpGitHub::Connected {
                    login: connected.login.clone(),
                },
            },
            is_done: chat.is_done,
        }
    }
}

/// What has to change for the user to see something new.
struct Changes {
    chat: watch::Receiver<Chat>,
    sign_ins: watch::Receiver<SignIns>,
    git_hub: watch::Receiver<GitHub>,
}

/// See the module's words. It ends once it is let go of.
#[derive(uniffi::Object)]
pub struct FirstSetUp {
    setup: host::FirstSetup,
    agents: AgentsVm,
    runtime: Handle,
    /// The same as `changes` has, to look at while somebody waits for those.
    chat: watch::Receiver<Chat>,
    sign_ins: watch::Receiver<SignIns>,
    git_hub: watch::Receiver<GitHub>,
    changes: Mutex<Changes>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// Starts the first set-up. Nothing where the user went through it.
    pub fn first_set_up(&self) -> Option<Arc<FirstSetUp>> {
        if config::is_intro_done(&config::load_config_from(&self.data_dir)) {
            return None;
        }
        let agents = self.view_models.agents.clone();
        let setup = host::FirstSetup::new(Needs {
            account: self.remembered.get().account,
            client: self.link.client().clone(),
            services: self.link.services(),
            agents: agents.clone(),
            setup: self.agent_setup.clone(),
            github: self.github.clone(),
            started: self.link.started(),
            runtime: self.link.handle().clone(),
        });
        let (chat, git_hub) = (setup.chat(), setup.github());
        let sign_ins = self.agent_setup.sign_ins();
        Some(Arc::new(FirstSetUp {
            changes: Mutex::new(Changes {
                chat: chat.clone(),
                sign_ins: sign_ins.clone(),
                git_hub: git_hub.clone(),
            }),
            setup,
            agents,
            runtime: self.link.handle().clone(),
            chat,
            sign_ins,
            git_hub,
            closed: Notify::new(),
        }))
    }

    /// Asks about the dashboard sync, unless the user was asked before.
    pub fn sync_question(&self) -> Option<SetUpSyncQuestion> {
        let is_asked = config::saved_cloud_choice(&self.data_dir).is_some();
        (!is_asked).then(|| {
            let question = SyncQuestion::new(None);
            SetUpSyncQuestion {
                lines: lines(&question.text),
                choices: question.choices.map(Into::into).into(),
            }
        })
    }

    /// Turns the dashboard sync on or off, as the user answered.
    pub async fn answer_sync(&self, is_on: bool) {
        let dir = self.data_dir.clone();
        // What went wrong is in the log. The next launch asks again then.
        let answer = async move { choose_cloud_sync(&dir, is_on).await };
        let _ = self.link.handle().spawn(answer).await;
    }
}

/// The question about the dashboard sync.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SetUpSyncQuestion {
    pub lines: Vec<SetUpLine>,
    pub choices: Vec<SetUpChoice>,
}

#[uniffi::export]
impl FirstSetUp {
    pub fn now(&self) -> SetUpChat {
        SetUpChat::of(
            &self.chat.borrow(),
            &self.sign_ins.borrow(),
            &self.git_hub.borrow(),
        )
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        let Changes {
            chat,
            sign_ins,
            git_hub,
        } = &mut *changes;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = chat.changed() => changed.is_ok(),
            changed = sign_ins.changed() => changed.is_ok(),
            changed = git_hub.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }

    /// Writes the rest of the message at once.
    pub fn finish_writing(&self) {
        self.setup.finish_writing();
    }

    /// The agents and providers to use, by their IDs.
    pub fn pick(&self, ids: Vec<String>) {
        self.setup.pick(|id| ids.iter().any(|picked| picked == id));
    }

    /// Goes on from how they stand.
    pub fn go_on(&self) {
        self.setup.go_on();
    }

    /// The models of one that can be used first.
    pub fn models(&self, of: &str) -> Vec<SetUpAgentModel> {
        let models = self.models_of(of).into_iter();
        let models = models.map(|model| SetUpAgentModel {
            id: model.id,
            label: model.label,
            window: model.window,
        });
        models.collect()
    }

    /// The one to use first, and its model where it has some.
    pub fn pick_first(&self, of: &str, model: Option<String>) {
        let Some(offered) = offered(of) else { return };
        let model = model.and_then(|id| self.models_of(of).into_iter().find(|one| one.id == id));
        self.setup.pick_first(offered, model);
    }

    pub fn pick_look(&self, mode: ThemeMode) {
        self.setup.pick_look(mode.into());
    }

    /// Answers what is asked about the user's privacy now.
    pub fn consent(&self, is_on: bool) {
        let asked = {
            let chat = self.chat.borrow();
            chat.messages.last().and_then(Message::asks_now).cloned()
        };
        if let Some(asked) = asked {
            self.setup.consent(&asked, is_on);
        }
    }

    /// Installs a program, or the package of Python's.
    pub fn install(&self, id: &str) {
        if let Some(of) = offered(id) {
            self.setup.install(of);
        }
    }

    /// Signs the user in to an agent, in the browser.
    pub fn sign_in(&self, id: &str) {
        if let Some(of) = offered(id) {
            self.setup.sign_in(of);
        }
    }

    /// Whether the user has signed in to it in a terminal.
    pub async fn check_sign_in(&self, id: &str) -> bool {
        let Some(of) = offered(id) else { return false };
        let looked = self.runtime.spawn(self.setup.check_sign_in(of));
        looked.await.unwrap_or_default()
    }

    /// The saved key as it may be shown.
    pub async fn key_preview(&self, id: &str) -> Option<String> {
        let preview = self.setup.key_preview(offered(id)?);
        self.runtime.spawn(preview).await.ok().flatten()
    }

    /// Saves a key, with the ID of the account that it goes with, and tries it.
    /// Gives why it can't be used.
    pub async fn save_key(&self, id: &str, key: String, account: Option<String>) -> Option<String> {
        let saved = self.setup.save_key(offered(id)?, key, account);
        let saved = self.runtime.spawn(saved).await;
        saved.unwrap_or_else(|_| Err(NOT_SAVED.to_owned())).err()
    }

    /// Saves where Ollama runs, and looks whether it does. Gives why not.
    pub async fn save_address(&self, id: &str, address: String) -> Option<String> {
        let saved = self.setup.save_address(offered(id)?, address);
        let saved = self.runtime.spawn(saved).await;
        saved.unwrap_or_else(|_| Err(NOT_SAVED.to_owned())).err()
    }

    /// Signs the user in to GitHub. The chat goes on once that is done.
    pub fn connect_git_hub(&self, by: GitHubMethod) {
        self.setup.connect_github(by.into());
    }

    pub fn stop_connecting_git_hub(&self) {
        self.setup.stop_connecting_github();
    }

    /// Goes on without GitHub.
    pub fn skip_git_hub(&self) {
        self.setup.skip_github();
    }

    /// Keeps the set-up from coming again.
    pub fn finish(&self) {
        self.setup.finish();
    }
}

const NOT_SAVED: &str = "Save failed";

impl FirstSetUp {
    fn models_of(&self, id: &str) -> Vec<Model> {
        self.agents.lineup().snapshot().models_of(id)
    }
}

/// The lines of a short text in Markdown.
fn lines(text: &str) -> Vec<SetUpLine> {
    let content = Content::parse(text, ImagePolicy::default());
    let mut lines = Vec::new();
    let blocks: Vec<_> = content.blocks().map(|(at, _)| at).collect();
    for at in blocks {
        collect(&content, at, &mut lines);
    }
    let lines = lines.into_iter().filter(|words| !words.is_empty());
    lines.map(|words| SetUpLine { words }).collect()
}

/// Adds the lines of the node `at`. What is within a line goes on in the last.
fn collect(content: &Content, at: usize, lines: &mut Vec<Vec<SetUpWords>>) {
    let is_inline = matches!(
        content.nodes[at].kind,
        Kind::Text(_) | Kind::Strong | Kind::Emphasis | Kind::Code(_) | Kind::Link { .. }
    );
    if is_inline {
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        if let Some(line) = lines.last_mut() {
            let plain = SetUpWords {
                text: String::new(),
                is_strong: false,
                is_slanted: false,
                is_code: false,
            };
            inline(content, at, plain, line);
        }
        return;
    }
    lines.push(Vec::new());
    for (child, _) in content.children(at) {
        collect(content, child, lines);
    }
}

fn inline(content: &Content, at: usize, mut like: SetUpWords, line: &mut Vec<SetUpWords>) {
    match &content.nodes[at].kind {
        Kind::Text(text) => {
            like.text = text.to_string();
            return line.push(like);
        }
        Kind::Code(text) => {
            like.text = text.to_string();
            like.is_code = true;
            return line.push(like);
        }
        Kind::Strong => like.is_strong = true,
        Kind::Emphasis => like.is_slanted = true,
        _ => {}
    }
    for (child, _) in content.children(at) {
        inline(content, child, like.clone(), line);
    }
}
