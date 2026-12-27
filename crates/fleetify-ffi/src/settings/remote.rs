//! The user's servers, for Settings → Remote, and ssh's questions while it
//! connects to them, which come up over whatever shows. The answers go one way,
//! to the core, and none is ever noted.

use std::sync::{Arc, OnceLock};

use fleetify_client::protocol::{self, ServerRemoved, ServerSetup, ServerState, ServerTest};
use fleetify_host::remote_servers::{Known, RemoteServers};
use fleetify_viewmodel::remote as vm;
use tokio::sync::{watch, Notify};
use tokio::task::{AbortHandle, JoinHandle};

use super::providers::ProviderStanding;
use crate::core::Core;

/// What a session on a server does unless the user says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerMode {
    /// Its agent runs there.
    Run,
    /// Its agent runs here, with the server's tools.
    Attach,
}

impl From<protocol::ServerMode> for ServerMode {
    fn from(mode: protocol::ServerMode) -> Self {
        match mode {
            protocol::ServerMode::Run => Self::Run,
            protocol::ServerMode::Attach => Self::Attach,
        }
    }
}

impl From<ServerMode> for protocol::ServerMode {
    fn from(mode: ServerMode) -> Self {
        match mode {
            ServerMode::Run => Self::Run,
            ServerMode::Attach => Self::Attach,
        }
    }
}

/// How freely agents run commands on a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerPolicy {
    ReadOnly,
    Ask,
    Full,
}

impl From<protocol::ServerPolicy> for ServerPolicy {
    fn from(policy: protocol::ServerPolicy) -> Self {
        match policy {
            protocol::ServerPolicy::ReadOnly => Self::ReadOnly,
            protocol::ServerPolicy::Ask => Self::Ask,
            protocol::ServerPolicy::Full => Self::Full,
        }
    }
}

impl From<ServerPolicy> for protocol::ServerPolicy {
    fn from(policy: ServerPolicy) -> Self {
        match policy {
            ServerPolicy::ReadOnly => Self::ReadOnly,
            ServerPolicy::Ask => Self::Ask,
            ServerPolicy::Full => Self::Full,
        }
    }
}

/// Where a server's address comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerSource {
    /// A `Host` of `~/.ssh/config`.
    Config,
    /// The fields.
    Typed,
}

impl From<vm::Source> for ServerSource {
    fn from(source: vm::Source) -> Self {
        match source {
            vm::Source::Config => Self::Config,
            vm::Source::Typed => Self::Typed,
        }
    }
}

impl From<ServerSource> for vm::Source {
    fn from(source: ServerSource) -> Self {
        match source {
            ServerSource::Config => Self::Config,
            ServerSource::Typed => Self::Typed,
        }
    }
}

/// What there is to pick from in the form.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerChoices {
    pub sources: Vec<ServerSourceChoice>,
    pub modes: Vec<ServerModeChoice>,
    pub policies: Vec<ServerPolicyChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerSourceChoice {
    pub source: ServerSource,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerModeChoice {
    pub mode: ServerMode,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerPolicyChoice {
    pub policy: ServerPolicy,
    pub name: String,
}

/// What is known of the servers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServersState {
    /// They have been read.
    pub is_listed: bool,
    /// Why they couldn't be.
    pub error: Option<String>,
    /// By name.
    pub servers: Vec<RemoteServer>,
    /// The question of ssh's to ask now.
    pub question: Option<ServerQuestion>,
}

/// A saved server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteServer {
    pub id: String,
    pub name: String,
    /// Where it is, with its system once that is known.
    pub place: String,
    /// The host of the ssh config that it is.
    pub alias: Option<String>,
    pub standing: ProviderStanding,
    /// What is said under an error that the app deals with by itself.
    pub note: Option<String>,
    /// The end of what ssh wrote before it failed.
    pub output: Option<String>,
    pub step: ServerStep,
    /// What there is on it, once that is known.
    pub findings: Option<ServerFindings>,
    /// What sessions do there unless the user says otherwise.
    pub defaults: String,
}

/// The one thing to do about a connection as it stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerStep {
    pub name: String,
    pub does: ServerPress,
}

/// What a press on a server's button does.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ServerPress {
    Run {
        deed: ServerDeed,
    },
    /// Shows ssh's question that has this ID.
    Ask {
        question: String,
    },
}

/// What is done with the connection to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ServerDeed {
    Connect,
    Disconnect,
    /// Looks again what there is.
    Probe,
}

impl From<vm::Deed> for ServerDeed {
    fn from(deed: vm::Deed) -> Self {
        match deed {
            vm::Deed::Connect => Self::Connect,
            vm::Deed::Disconnect => Self::Disconnect,
            vm::Deed::Probe => Self::Probe,
        }
    }
}

impl From<ServerDeed> for vm::Deed {
    fn from(deed: ServerDeed) -> Self {
        match deed {
            ServerDeed::Connect => Self::Connect,
            ServerDeed::Disconnect => Self::Disconnect,
            ServerDeed::Probe => Self::Probe,
        }
    }
}

/// What there is on a server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerFindings {
    pub agents: Vec<ServerAgent>,
    /// What keeps agents or git from working there.
    pub blocker: Option<String>,
}

/// An agent on a server, and whether it is signed in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerAgent {
    pub text: String,
    /// The user has to sign in to it there.
    pub signs_in: bool,
}

/// A question of ssh's.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerQuestion {
    pub id: String,
    pub asks: ServerAsks,
}

/// How it is put to the user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ServerAsks {
    /// Whether to trust a server that is new. The answer to that is `yes`.
    Trust {
        question: String,
        /// What the key is known by, under what it is called, else whatever
        /// ssh said of it.
        name: Option<String>,
        key: String,
    },
    /// Something to type.
    Answer {
        title: String,
        question: String,
        is_secret: bool,
        note: Option<String>,
    },
}

impl From<vm::Asked> for ServerAsks {
    fn from(asked: vm::Asked) -> Self {
        match asked {
            vm::Asked::Trust {
                question,
                name,
                key,
            } => Self::Trust {
                question,
                name,
                key,
            },
            vm::Asked::Answer {
                title,
                question,
                is_secret,
                note,
            } => Self::Answer {
                title,
                question,
                is_secret,
                note: note.map(str::to_owned),
            },
        }
    }
}

/// What a server is added or changed with, as it is filled in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerForm {
    pub name: String,
    pub source: ServerSource,
    /// The host of the ssh config.
    pub alias: String,
    pub host: String,
    pub user: String,
    pub port: String,
    pub key_file: String,
    pub folder: String,
    pub mode: ServerMode,
    pub policy: ServerPolicy,
    pub sends_keys: bool,
}

impl From<vm::Form> for ServerForm {
    fn from(form: vm::Form) -> Self {
        Self {
            name: form.name,
            source: form.source.into(),
            alias: form.alias,
            host: form.host,
            user: form.user,
            port: form.port,
            key_file: form.key_file,
            folder: form.folder,
            mode: form.mode.into(),
            policy: form.policy.into(),
            sends_keys: form.sends_keys,
        }
    }
}

impl From<ServerForm> for vm::Form {
    fn from(form: ServerForm) -> Self {
        Self {
            name: form.name,
            source: form.source.into(),
            alias: form.alias,
            host: form.host,
            user: form.user,
            port: form.port,
            key_file: form.key_file,
            folder: form.folder,
            mode: form.mode.into(),
            policy: form.policy.into(),
            sends_keys: form.sends_keys,
        }
    }
}

/// A host of the user's ssh config.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SshHost {
    pub alias: String,
    /// What the config says of it. It can be empty.
    pub place: String,
}

/// What became of trying a server out.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ServerTrialOutcome {
    /// ssh got in.
    Reached { says: String },
    /// ssh didn't, and wrote something at the end.
    Failed { why: String, output: Option<String> },
    /// It couldn't be tried as it is filled in.
    Refused { why: String },
    /// Nobody waited for it any more.
    Stopped,
}

/// A server that is being tried out before it is saved.
#[derive(uniffi::Object)]
pub struct ServerTrial {
    setup: ServerSetup,
    work: tokio::sync::Mutex<Option<JoinHandle<Result<ServerTest, String>>>>,
    stop: AbortHandle,
    came_of_it: OnceLock<ServerTest>,
}

impl Drop for ServerTrial {
    fn drop(&mut self) {
        self.stop.abort();
    }
}

#[uniffi::export]
impl ServerTrial {
    /// Returns once it is over. To be asked for once.
    pub async fn outcome(&self) -> ServerTrialOutcome {
        let Some(work) = self.work.lock().await.take() else {
            return ServerTrialOutcome::Stopped;
        };
        let test = match work.await {
            Ok(Ok(test)) => test,
            Ok(Err(why)) => return ServerTrialOutcome::Refused { why },
            Err(error) if error.is_cancelled() => return ServerTrialOutcome::Stopped,
            Err(error) => {
                return ServerTrialOutcome::Refused {
                    why: error.to_string(),
                }
            }
        };
        let outcome = match &test {
            ServerTest::Reached(found) => ServerTrialOutcome::Reached {
                says: vm::reached(found),
            },
            ServerTest::Failed(why) => ServerTrialOutcome::Failed {
                why: why.message.clone(),
                output: written(&why.detail),
            },
        };
        // It is asked for once.
        let _ = self.came_of_it.set(test);
        outcome
    }

    /// Gives up. Nobody is asked anything for it any more.
    pub fn stop(&self) {
        self.stop.abort();
    }
}

/// What ssh wrote, if that was anything.
fn written(detail: &str) -> Option<String> {
    (!detail.trim().is_empty()).then(|| detail.to_owned())
}

impl From<&protocol::Server> for RemoteServer {
    fn from(server: &protocol::Server) -> Self {
        let (name, step) = vm::next_step(&server.state);
        let does = match step {
            vm::Step::Run(deed) => ServerPress::Run { deed: deed.into() },
            vm::Step::Ask(question) => ServerPress::Ask { question },
        };
        let output = match &server.state {
            ServerState::Error { why, .. } => written(&why.detail),
            _ => None,
        };
        Self {
            id: server.id.clone(),
            name: server.setup.name.clone(),
            place: vm::place(server),
            alias: server.setup.ssh_alias.clone(),
            standing: vm::standing(&server.state).into(),
            note: vm::retry_note(&server.state).map(str::to_owned),
            output,
            step: ServerStep {
                name: name.to_owned(),
                does,
            },
            findings: server
                .probe
                .as_ref()
                .map(|probe| findings(vm::found(probe))),
            defaults: vm::defaults(&server.setup),
        }
    }
}

fn findings(found: vm::Found) -> ServerFindings {
    let agents = found.agents.into_iter();
    ServerFindings {
        agents: agents
            .map(|(text, signs_in)| ServerAgent { text, signs_in })
            .collect(),
        blocker: found.blocker.map(str::to_owned),
    }
}

impl From<&Known> for ServersState {
    fn from(now: &Known) -> Self {
        let servers = &now.servers;
        let question = servers.prompt().map(|prompt| {
            let server = servers.get(&prompt.connection_id);
            let name = server.map(|server| &*server.setup.name);
            ServerQuestion {
                id: prompt.id.clone(),
                asks: vm::Asked::of(prompt, name).into(),
            }
        });
        Self {
            is_listed: servers.is_listed(),
            error: now.error.clone(),
            servers: servers.all().iter().map(Into::into).collect(),
            question,
        }
    }
}

/// The user's servers. What was changed is in [`now`](Self::now) as soon as the
/// change returns.
#[derive(uniffi::Object)]
pub struct ServersUpdates {
    servers: RemoteServers,
    /// Held by whoever waits for the next one.
    changes: tokio::sync::Mutex<watch::Receiver<Known>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    pub fn server_choices(&self) -> ServerChoices {
        let sources = vm::Source::ALL.map(|(source, name)| ServerSourceChoice {
            source: source.into(),
            name: name.to_owned(),
        });
        let modes = vm::MODES.map(|(mode, name)| ServerModeChoice {
            mode: mode.into(),
            name: name.to_owned(),
        });
        let policies = vm::POLICIES.map(|(policy, name)| ServerPolicyChoice {
            policy: policy.into(),
            name: name.to_owned(),
        });
        ServerChoices {
            sources: sources.into(),
            modes: modes.into(),
            policies: policies.into(),
        }
    }

    /// The servers, and ssh's questions.
    pub fn servers(&self) -> ServersUpdates {
        ServersUpdates {
            changes: tokio::sync::Mutex::new(self.servers.watch()),
            servers: self.servers.clone(),
            closed: Notify::new(),
        }
    }

    /// Reads the servers again.
    pub fn read_servers(&self) {
        let servers = self.servers.clone();
        self.link
            .handle()
            .spawn(async move { servers.read().await });
    }

    /// The hosts of the user's ssh config that aren't saved yet.
    pub async fn ssh_hosts(&self) -> Vec<SshHost> {
        let servers = self.servers.clone();
        let hosts = self.done(async move { servers.hosts().await }).await;
        let hosts = hosts.unwrap_or_default().into_iter();
        hosts
            .map(|host| SshHost {
                place: vm::where_it_is(&host),
                alias: host.alias,
            })
            .collect()
    }

    /// Does something about the connection to the server `id`. How it goes
    /// comes as its state. Returns why it was refused.
    pub async fn run_on_server(&self, deed: ServerDeed, id: String) -> Option<String> {
        let servers = self.servers.clone();
        let done = async move { servers.run(deed.into(), &id).await };
        said(self.done(done).await)
    }

    /// The form to change the server `id`, or for a new one, at the `host` of
    /// the ssh config where there is one. Nothing where the server is gone.
    pub fn server_form(&self, id: Option<String>, host: Option<String>) -> Option<ServerForm> {
        let Some(id) = id else {
            return Some(vm::Form::new(host.as_deref()).into());
        };
        let now = self.servers.watch();
        let now = now.borrow();
        let server = now.servers.get(&id)?;
        Some(vm::Form::of(&server.setup).into())
    }

    /// What is wrong with a form.
    pub fn server_form_error(&self, form: ServerForm) -> Option<String> {
        let setup = vm::Form::from(form).setup();
        setup.err().map(str::to_owned)
    }

    /// Tries a server out as it is filled in. Nothing where something is wrong
    /// with the form.
    pub fn try_server(&self, form: ServerForm) -> Option<Arc<ServerTrial>> {
        let setup = vm::Form::from(form).setup().ok()?;
        let (servers, tried) = (self.servers.clone(), setup.clone());
        let work = async move { servers.test(tried).await };
        let work = self.link.handle().spawn(work);
        Some(Arc::new(ServerTrial {
            setup,
            stop: work.abort_handle(),
            work: tokio::sync::Mutex::new(Some(work)),
            came_of_it: OnceLock::new(),
        }))
    }

    /// Saves a new server, or what is new about the server `id`. `trial` is how
    /// it was tried out before, as it is now. Returns why not.
    pub async fn save_server(
        &self,
        id: Option<String>,
        form: ServerForm,
        trial: Option<Arc<ServerTrial>>,
    ) -> Option<String> {
        let setup = match vm::Form::from(form).setup() {
            Ok(setup) => setup,
            Err(why) => return Some(why.to_owned()),
        };
        let tested = trial.and_then(|trial| {
            let came_of_it = trial.came_of_it.get()?.clone();
            Some((trial.setup.clone(), came_of_it))
        });
        let servers = self.servers.clone();
        let saved = async move { servers.save(id.as_deref(), setup, tested).await };
        said(self.done(saved).await)
    }

    /// Forgets the server `id`. Returns why it stays.
    pub async fn remove_server(&self, id: String) -> Option<String> {
        let (servers, of) = (self.servers.clone(), id.clone());
        let removed = async move { servers.remove(&of).await };
        match self.done(removed).await {
            Ok(Ok(ServerRemoved::Gone)) => None,
            Ok(Ok(ServerRemoved::InUse(sessions))) => {
                let now = self.servers.watch();
                let now = now.borrow();
                let name = now.servers.get(&id).map(|server| &*server.setup.name);
                Some(vm::in_use(name.unwrap_or_default(), &sessions))
            }
            Ok(Err(why)) => Some(why),
            Err(error) => Some(error.to_string()),
        }
    }

    /// Asks the question `id` of ssh's now.
    pub fn open_server_question(&self, id: &str) {
        self.servers.open_prompt(id);
    }

    /// Answers it. Nothing cancels what asks it.
    pub fn answer_server_question(&self, id: &str, answer: Option<String>) {
        self.servers.answer(id, answer);
    }
}

/// Why something wasn't done.
fn said(done: Result<Result<(), String>, tokio::task::JoinError>) -> Option<String> {
    match done {
        Ok(done) => done.err(),
        Err(error) => Some(error.to_string()),
    }
}

#[uniffi::export]
impl ServersUpdates {
    pub fn now(&self) -> ServersState {
        (&*self.servers.watch().borrow()).into()
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits, or will.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}
