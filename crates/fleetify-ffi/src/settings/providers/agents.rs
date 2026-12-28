//! The agents that run as programs: whether they are there, and signed in.

use fleetify_client::protocol::{KeyProvider, LoginKind, ScannedAgent};
use fleetify_desktop::installers;
use fleetify_host::agent_setup::SignIns;
use fleetify_host::provider_changes::{self, SDK};
use fleetify_viewmodel::agents::{Agent, Kind, Lineup};
use fleetify_viewmodel::settings::providers as vm;
use fleetify_viewmodel::settings::providers::Scan;
use fleetify_viewmodel::settings::sign_in::{Phase, SignIn, SignInKey};
use tokio::sync::watch;

use super::ProviderStanding;
use crate::core::Core;
use crate::updates::Updates;

/// The agents, in the order they are listed.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct AgentTiles {
    pub agents: Vec<AgentTile>,
    /// Whether there is something to show: the agents are known, and they were
    /// looked for once.
    pub is_there: bool,
    pub is_looking: bool,
    /// They were looked for, and nothing was ever answered.
    pub has_failed: bool,
}

#[derive(Clone, PartialEq, uniffi::Record)]
pub struct AgentTile {
    pub id: String,
    pub name: String,
    /// Whether it is offered in the app.
    pub is_on: bool,
    pub is_default: bool,
    pub standing: ProviderStanding,
    /// It is a Python package, and is signed in with a key of its own.
    pub is_package: bool,
    pub is_installed: bool,
    pub is_signed_in: bool,
    /// Whether it does nothing before a sign-in.
    pub needs_sign_in: bool,
    /// How the app signs it in, where it can.
    pub login: Option<AgentLogin>,
    /// How to install it, and to sign in, in a terminal.
    pub install_command: Option<String>,
    pub login_command: Option<String>,
    /// What it wants typed in its own window to sign in, once it runs.
    pub typed_to_sign_in: Option<String>,
    /// The providers whose keys it takes.
    pub key_providers: Vec<AgentKeyProvider>,
    pub sign_ins: Vec<AgentSignIn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AgentLogin {
    Browser,
    /// With the key of a provider whose models it is to run.
    ProviderKey,
    /// Only by itself, in a terminal.
    Command,
    ApiKey,
}

/// A provider of models that an agent takes a key of.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentKeyProvider {
    pub id: String,
    pub label: String,
}

/// A sign-in of an agent, as it goes.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentSignIn {
    /// Nothing for the agent's own login.
    pub account: Option<String>,
    pub phase: SignInPhase,
    /// The page to sign in on.
    pub page: Option<String>,
    /// A code to confirm there.
    pub code: Option<String>,
    /// Whether it waits for a code that the page shows.
    pub wants_code: bool,
    pub is_code_sent: bool,
    pub signed_in_as: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SignInPhase {
    Starting,
    /// For the user, in the browser.
    Waiting,
    /// The agent is asked whether it is signed in now.
    Checking,
    Done,
    Failed,
    Cancelled,
}

/// The Python of this computer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoundPython {
    pub is_installed: bool,
    pub version: String,
}

impl From<&KeyProvider> for AgentKeyProvider {
    fn from(provider: &KeyProvider) -> Self {
        Self {
            id: provider.id.clone(),
            label: provider.label.clone(),
        }
    }
}

impl From<LoginKind> for AgentLogin {
    fn from(kind: LoginKind) -> Self {
        match kind {
            LoginKind::Browser => Self::Browser,
            LoginKind::ProviderKey => Self::ProviderKey,
            LoginKind::Command => Self::Command,
            LoginKind::ApiKey => Self::ApiKey,
        }
    }
}

impl AgentSignIn {
    pub(crate) fn of(key: &SignInKey, sign_in: &SignIn) -> Self {
        let asked = sign_in.asked.clone();
        Self {
            account: key.account.clone(),
            phase: match sign_in.phase {
                Phase::Starting => SignInPhase::Starting,
                Phase::Waiting => SignInPhase::Waiting,
                Phase::Checking => SignInPhase::Checking,
                Phase::Done => SignInPhase::Done,
                Phase::Failed => SignInPhase::Failed,
                Phase::Cancelled => SignInPhase::Cancelled,
            },
            page: asked.url,
            code: asked.code,
            wants_code: asked.wants_code,
            is_code_sent: sign_in.code_sent,
            signed_in_as: asked.signed_in_as,
            error: sign_in.error.clone(),
        }
    }
}

impl AgentTile {
    fn of(agent: &Agent, scan: &Scan, sign_ins: &SignIns) -> Self {
        let id = &agent.spec.id;
        let found = scan.of(id);
        let is = |what: fn(&ScannedAgent) -> bool| found.is_some_and(what);
        let own = sign_ins.get(&SignInKey::new(id, None));
        let its = sign_ins.iter().filter(|(key, _)| key.agent == *id);
        let mut its: Vec<_> = its
            .map(|(key, sign_in)| AgentSignIn::of(key, sign_in))
            .collect();
        // The map has no order, and the same ones are to be equal.
        its.sort_by(|a, b| a.account.cmp(&b.account));
        let providers = found.map(|found| {
            let providers = found.key_providers.iter();
            providers.map(AgentKeyProvider::from).collect()
        });
        Self {
            name: agent.spec.display_name.clone(),
            is_on: agent.connected,
            is_default: agent.is_default,
            standing: vm::agent_standing(scan, id, own).into(),
            is_package: id == SDK,
            is_installed: is(|found| found.installed),
            is_signed_in: is(|found| found.authenticated),
            needs_sign_in: is(|found| found.auth_required),
            login: found.and_then(|found| found.login_kind).map(Into::into),
            install_command: vm::install_hint(agent, found),
            login_command: vm::login_hint(agent, found),
            typed_to_sign_in: vm::typed_to_sign_in(id).map(str::to_owned),
            key_providers: providers.unwrap_or_default(),
            sign_ins: its,
            id: id.clone(),
        }
    }
}

impl AgentTiles {
    fn of(lineup: &Lineup, scan: &Scan, sign_ins: &SignIns) -> Self {
        let programs = lineup.agents.iter();
        let programs = programs.filter(|agent| agent.spec.kind == Kind::Cli);
        Self {
            agents: programs
                .map(|agent| AgentTile::of(agent, scan, sign_ins))
                .collect(),
            is_there: !lineup.agents.is_empty() && (scan.agents.is_some() || scan.has_failed),
            is_looking: scan.is_running,
            has_failed: scan.has_failed,
        }
    }
}

/// One subscriber's updates of the agents. Each comes whole.
#[derive(uniffi::Object)]
pub struct AgentTilesUpdates {
    core: fleetify_viewmodel::agents::AgentsVm,
    lineup: Updates<Lineup>,
    /// Held by whoever waits for the next one.
    seen: tokio::sync::Mutex<Seen>,
}

struct Seen {
    scan: watch::Receiver<Scan>,
    sign_ins: watch::Receiver<SignIns>,
    told: Option<AgentTiles>,
}

#[uniffi::export]
impl AgentTilesUpdates {
    /// The agents once something of them is new, at first at once. Nothing once
    /// the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> Option<AgentTiles> {
        let mut seen = self.seen.lock().await;
        let Seen {
            scan,
            sign_ins,
            told,
        } = &mut *seen;
        loop {
            let goes_on = tokio::select! {
                lineup = self.lineup.next() => lineup.is_some(),
                changed = scan.changed() => changed.is_ok(),
                changed = sign_ins.changed() => changed.is_ok(),
            };
            if !goes_on {
                return None;
            }
            let lineup = self.core.lineup().snapshot();
            let now = AgentTiles::of(&lineup, &scan.borrow(), &sign_ins.borrow());
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.lineup.close();
    }
}

#[uniffi::export]
impl Core {
    /// The agents that run as programs, for as long as somebody follows them.
    pub fn agent_tiles(&self) -> AgentTilesUpdates {
        let agents = self.view_models.agents.clone();
        AgentTilesUpdates {
            lineup: Updates::of(agents.lineup()),
            core: agents,
            seen: tokio::sync::Mutex::new(Seen {
                scan: self.agent_setup.scan(),
                sign_ins: self.agent_setup.sign_ins(),
                told: None,
            }),
        }
    }

    /// Looks for the agents on this computer: `anew`, or only if that is some
    /// time ago.
    pub fn look_for_agents(&self, anew: bool) {
        self.agent_setup.look(anew);
    }

    /// Starts to sign an agent in, or one of its accounts.
    pub fn sign_in_agent(&self, agent: String, account: Option<String>) {
        self.agent_setup
            .sign_in(SignInKey::new(&agent, account.as_deref()));
    }

    pub fn cancel_agent_sign_in(&self, agent: String, account: Option<String>) {
        self.agent_setup
            .cancel(&SignInKey::new(&agent, account.as_deref()));
    }

    /// Hands a sign-in the code that its page shows.
    pub fn send_sign_in_code(&self, agent: String, account: Option<String>, code: String) {
        self.agent_setup
            .submit(SignInKey::new(&agent, account.as_deref()), code);
    }

    /// Installs an agent, and looks for it. Returns why it couldn't.
    pub async fn install_agent(&self, id: String) -> Option<String> {
        let setup = self.agent_setup.clone();
        let installed = async move { provider_changes::install_agent(&setup, id).await };
        match self.done(installed).await {
            Ok(installed) => installed.err(),
            Err(error) => Some(error.to_string()),
        }
    }

    /// Looks for the Python that the agent which is a package runs on.
    pub async fn python(&self) -> Option<FoundPython> {
        let found = self.done(installers::check_python_runtime()).await.ok()?;
        Some(FoundPython {
            is_installed: found["installed"] == true,
            version: found["version"].as_str().unwrap_or_default().to_owned(),
        })
    }

    /// Saves the key of the agent that is a package. Returns why it couldn't.
    pub async fn save_package_key(&self, key: String) -> Option<String> {
        let setup = self.agent_setup.clone();
        self.change(|host| async move { provider_changes::save_sdk_key(&*host, &setup, key).await })
            .await
    }

    /// Gives an agent, or one of its accounts, the key of a provider. Returns
    /// why it isn't signed in with it.
    pub async fn add_agent_key(
        &self,
        agent: String,
        account: Option<String>,
        provider: String,
        key: String,
    ) -> Option<String> {
        let lineup = self.view_models.agents.lineup().snapshot();
        let known = lineup.agents.iter().find(|known| known.spec.id == agent);
        let name = known.map_or_else(|| agent.clone(), |known| known.spec.display_name.clone());
        let (client, setup) = (self.link.client().clone(), self.agent_setup.clone());
        let of = SignInKey::new(&agent, account.as_deref());
        let added = async move {
            provider_changes::add_agent_key(&client, &setup, of, &name, provider, key).await
        };
        match self.done(added).await {
            Ok(added) => added.err(),
            Err(error) => Some(error.to_string()),
        }
    }
}
