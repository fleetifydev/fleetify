//! The MCP servers that every agent gets, for Settings → Tools & MCPs. What a
//! server is set up with and what a bundle is told can be secret: none of it is
//! ever noted.

use std::sync::Arc;

use fleetify_client::protocol::{self, McpServer};
use fleetify_host::mcp_servers::{Known, McpStore};
use fleetify_viewmodel::mcp as vm;
use serde_json::Map;
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};

use super::providers::ProviderStanding;
use super::said;
use crate::core::Core;

/// A server, as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpServerCard {
    /// No other has it.
    pub name: String,
    pub standing: ProviderStanding,
    /// What went wrong, where something did.
    pub error: Option<String>,
    /// What it runs, or where it is.
    pub summary: String,
    pub warning: Option<String>,
    /// The user has to sign in to it, and can.
    pub needs_sign_in: bool,
    /// There may be a sign-in to end.
    pub has_sign_in: bool,
}

/// What is known of the servers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpServersState {
    /// They have been read once.
    pub is_listed: bool,
    pub is_reading: bool,
    /// All of them are looked at.
    pub is_refreshing: bool,
    /// What went wrong the last time they were read or looked at.
    pub error: Option<String>,
    pub servers: Vec<McpServerCard>,
}

/// How an agent reaches a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum McpKind {
    /// The agent starts it.
    Stdio,
    Http,
    Sse,
    Ws,
}

impl From<vm::Kind> for McpKind {
    fn from(kind: vm::Kind) -> Self {
        match kind {
            vm::Kind::Stdio => Self::Stdio,
            vm::Kind::Http => Self::Http,
            vm::Kind::Sse => Self::Sse,
            vm::Kind::Ws => Self::Ws,
        }
    }
}

impl From<McpKind> for vm::Kind {
    fn from(kind: McpKind) -> Self {
        match kind {
            McpKind::Stdio => Self::Stdio,
            McpKind::Http => Self::Http,
            McpKind::Sse => Self::Sse,
            McpKind::Ws => Self::Ws,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpKindChoice {
    pub kind: McpKind,
    pub name: String,
}

/// How the app signs in to a server that wants it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum McpSignIn {
    /// It finds out how, and registers itself.
    Automatic,
    /// With a client that the user registered.
    OwnClient,
}

impl From<vm::SignIn> for McpSignIn {
    fn from(sign_in: vm::SignIn) -> Self {
        match sign_in {
            vm::SignIn::Automatic => Self::Automatic,
            vm::SignIn::Own => Self::OwnClient,
        }
    }
}

impl From<McpSignIn> for vm::SignIn {
    fn from(sign_in: McpSignIn) -> Self {
        match sign_in {
            McpSignIn::Automatic => Self::Automatic,
            McpSignIn::OwnClient => Self::Own,
        }
    }
}

/// A variable of a server's environment, or a header.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpPair {
    pub name: String,
    pub value: String,
}

/// What is filled in to add or change a server.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpForm {
    pub name: String,
    pub kind: McpKind,
    pub command: String,
    /// One on each line.
    pub args: String,
    pub env: Vec<McpPair>,
    pub url: String,
    pub headers: Vec<McpPair>,
    pub sign_in: McpSignIn,
    pub client_id: String,
    pub client_secret: String,
    pub metadata_url: String,
    /// A command that prints more headers.
    pub helper: String,
    /// The tools that run without asking.
    pub unasked: Vec<String>,
    pub is_on: bool,
}

fn shown(pairs: Vec<(String, String)>) -> Vec<McpPair> {
    let pairs = pairs.into_iter();
    pairs.map(|(name, value)| McpPair { name, value }).collect()
}

fn filled(pairs: Vec<McpPair>) -> Vec<(String, String)> {
    let pairs = pairs.into_iter();
    pairs.map(|pair| (pair.name, pair.value)).collect()
}

impl From<vm::Form> for McpForm {
    fn from(form: vm::Form) -> Self {
        Self {
            name: form.name,
            kind: form.kind.into(),
            command: form.command,
            args: form.args,
            env: shown(form.env),
            url: form.url,
            headers: shown(form.headers),
            sign_in: form.sign_in.into(),
            client_id: form.client_id,
            client_secret: form.client_secret,
            metadata_url: form.metadata_url,
            helper: form.helper,
            unasked: form.unasked,
            is_on: form.is_on,
        }
    }
}

impl From<McpForm> for vm::Form {
    fn from(form: McpForm) -> Self {
        Self {
            name: form.name,
            kind: form.kind.into(),
            command: form.command,
            args: form.args,
            env: filled(form.env),
            url: form.url,
            headers: filled(form.headers),
            sign_in: form.sign_in.into(),
            client_id: form.client_id,
            client_secret: form.client_secret,
            metadata_url: form.metadata_url,
            helper: form.helper,
            unasked: form.unasked,
            is_on: form.is_on,
        }
    }
}

/// Something that a server can do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpServerTool {
    pub name: String,
    pub about: Option<String>,
}

/// What came of asking for a sign-in.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum McpSignInStart {
    /// The user goes on with it on this page.
    Page {
        address: String,
    },
    Refused {
        why: String,
    },
}

/// Something that a bundle wants to be told.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpBundleSetting {
    pub title: String,
    pub about: Option<String>,
    /// It is answered with yes or no, and else with words.
    pub is_yes_or_no: bool,
    pub is_required: bool,
    pub is_secret: bool,
    /// What its field shows while it is empty.
    pub hint: String,
    /// What it is unless the user says otherwise, for a yes or no.
    pub is_on: bool,
}

/// What the user answers to one of them.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum McpBundleAnswer {
    Typed {
        text: String,
    },
    /// Nothing until they pick one.
    Turned {
        is_on: Option<bool>,
    },
}

/// What came of reading a bundle.
#[derive(Clone, uniffi::Enum)]
pub enum McpBundleReading {
    Read { bundle: Arc<McpBundle> },
    Refused { why: String },
}

/// The servers. What was changed is in [`now`](Self::now) as soon as the change
/// returns.
#[derive(uniffi::Object)]
pub struct McpServersUpdates {
    servers: McpStore,
    /// Held by whoever waits for the next one.
    changes: tokio::sync::Mutex<watch::Receiver<Known>>,
    closed: Notify,
}

#[uniffi::export]
impl McpServersUpdates {
    /// Those in `signing`, which the user signs in to right now, count as looked
    /// at.
    pub fn now(&self, signing: &[String]) -> McpServersState {
        let now = self.servers.watch();
        let now = now.borrow();
        let servers = now.servers.all().iter();
        McpServersState {
            is_listed: now.servers.is_listed(),
            is_reading: now.is_reading,
            is_refreshing: now.is_refreshing,
            error: now.error.clone(),
            servers: servers
                .map(|server| card(server, signing.contains(&server.name)))
                .collect(),
        }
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

fn card(server: &McpServer, is_signing: bool) -> McpServerCard {
    let mut server = server.clone();
    if is_signing {
        server.status.status = protocol::McpStatus::Checking;
    }
    let has_failed = server.status.status == protocol::McpStatus::Failed;
    McpServerCard {
        standing: vm::standing(&server.status).into(),
        summary: vm::summary(&server.config),
        needs_sign_in: vm::needs_sign_in(&server),
        has_sign_in: vm::has_sign_in(&server),
        error: server.status.error.filter(|_| has_failed).and_then(some),
        warning: server.warning.and_then(some),
        name: server.name,
    }
}

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// A server that is being added or changed, as it was when that began.
#[derive(uniffi::Object)]
pub struct McpServerEdit {
    saved: Option<McpServer>,
    servers: McpStore,
    runtime: Handle,
}

#[uniffi::export]
impl McpServerEdit {
    /// What its form holds at first.
    pub fn form(&self) -> McpForm {
        let form = self.saved.as_ref().map(vm::Form::of);
        form.unwrap_or_default().into()
    }

    /// What it is known to be able to do.
    pub fn tools(&self) -> Vec<McpServerTool> {
        let tools = self.saved.iter().flat_map(|server| &server.status.tools);
        tools
            .map(|tool| McpServerTool {
                name: tool.name.clone(),
                about: tool.description.clone().and_then(some),
            })
            .collect()
    }

    /// Saves it as it is filled in. Returns why not.
    pub async fn save(&self, form: McpForm) -> Option<String> {
        let form = vm::Form::from(form);
        let saved = self.saved.as_ref().map(|server| &server.config);
        let config = match form.config(saved) {
            Ok(config) => config,
            Err(why) => return Some(why.to_owned()),
        };
        let (servers, is_new) = (self.servers.clone(), saved.is_none());
        let save = async move { servers.save(&form.name, &config, is_new).await };
        said(self.runtime.spawn(save).await)
    }
}

/// An MCP bundle that the backend has read, and could install.
#[derive(uniffi::Object)]
pub struct McpBundle {
    bundle: protocol::McpBundle,
    settings: Vec<vm::Setting>,
    servers: McpStore,
    runtime: Handle,
}

#[uniffi::export]
impl McpBundle {
    pub fn name(&self) -> String {
        let name = self.bundle.display_name.clone().and_then(some);
        name.unwrap_or_else(|| self.bundle.name.clone())
    }

    pub fn version(&self) -> Option<String> {
        self.bundle.version.clone().and_then(some)
    }

    /// What its maker says of it.
    pub fn description(&self) -> Option<String> {
        self.bundle.description.clone().and_then(some)
    }

    /// What installing it does.
    pub fn about(&self) -> String {
        vm::about(&self.bundle)
    }

    /// What it wants to be told, in its maker's order.
    pub fn settings(&self) -> Vec<McpBundleSetting> {
        let settings = self.settings.iter().cloned();
        settings
            .map(|setting| McpBundleSetting {
                title: setting.title,
                about: setting.about,
                is_yes_or_no: setting.kind == vm::SettingKind::YesOrNo,
                is_required: setting.is_required,
                is_secret: setting.is_secret,
                hint: setting.hint,
                is_on: setting.is_on,
            })
            .collect()
    }

    /// Installs it with an answer to each of its settings, in their order. Its
    /// server shows then, and is looked at. Returns why not.
    pub async fn install(&self, answers: Vec<McpBundleAnswer>) -> Option<String> {
        let mut values = Map::new();
        for (setting, answer) in self.settings.iter().zip(answers) {
            let value = match answer {
                McpBundleAnswer::Typed { text } => match setting.value(&text) {
                    Ok(value) => value,
                    Err(why) => return Some(why),
                },
                McpBundleAnswer::Turned { is_on } => setting.turned(is_on),
            };
            values.extend(value.map(|value| (setting.key.clone(), value)));
        }
        let (servers, id) = (self.servers.clone(), self.bundle.id.clone());
        let install = async move { servers.install(&id, &values).await };
        said(self.runtime.spawn(install).await)
    }
}

#[uniffi::export]
impl Core {
    pub fn mcp_kinds(&self) -> Vec<McpKindChoice> {
        let kinds = vm::Kind::ALL.map(|kind| McpKindChoice {
            kind: kind.into(),
            name: kind.name().to_owned(),
        });
        kinds.into()
    }

    pub fn mcp_servers(&self) -> McpServersUpdates {
        McpServersUpdates {
            changes: tokio::sync::Mutex::new(self.mcp.watch()),
            servers: self.mcp.clone(),
            closed: Notify::new(),
        }
    }

    /// Reads them again. What went wrong before shows no more, unless this is
    /// done `quietly`.
    pub fn read_mcp_servers(&self, quietly: bool) {
        if quietly {
            self.mcp.read_quietly();
        } else {
            self.mcp.read();
        }
    }

    /// Has all of them looked at, and reads them again.
    pub fn refresh_mcp_servers(&self) {
        self.mcp.refresh();
    }

    /// Looks at one. Returns whether a sign-in to it, if one goes on, is over:
    /// it worked, it didn't, or the server is gone.
    pub async fn look_at_mcp_server(&self, name: String) -> bool {
        // It says itself what went wrong.
        let _ = self.mcp.probe(&name).await;
        let now = self.mcp.watch();
        let now = now.borrow();
        let server = now.servers.get(&name);
        server.is_none_or(|server| vm::is_settled(&server.status))
    }

    /// Begins to change the server called `name`, or to add one. Nothing where
    /// that one is gone.
    pub fn edit_mcp_server(&self, name: Option<String>) -> Option<Arc<McpServerEdit>> {
        let saved = match name {
            Some(name) => Some(self.mcp.watch().borrow().servers.get(&name)?.clone()),
            None => None,
        };
        Some(Arc::new(McpServerEdit {
            saved,
            servers: self.mcp.clone(),
            runtime: self.link.handle().clone(),
        }))
    }

    /// Forgets a server. Returns why it stays.
    pub async fn remove_mcp_server(&self, name: String) -> Option<String> {
        let servers = self.mcp.clone();
        said(self.done(async move { servers.remove(&name).await }).await)
    }

    /// Begins a sign-in to a server.
    pub async fn sign_in_to_mcp_server(&self, name: String) -> McpSignInStart {
        let servers = self.mcp.clone();
        let page = self.done(async move { servers.sign_in(&name).await }).await;
        match page.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(address) => McpSignInStart::Page { address },
            Err(why) => McpSignInStart::Refused { why },
        }
    }

    /// Returns why it was refused.
    pub async fn sign_out_of_mcp_server(&self, name: String) -> Option<String> {
        let servers = self.mcp.clone();
        said(
            self.done(async move { servers.sign_out(&name).await })
                .await,
        )
    }

    /// The file they are saved in. Nothing where the backend can't say.
    pub async fn mcp_file(&self) -> Option<String> {
        let servers = self.mcp.clone();
        let file = self.done(async move { servers.file().await }).await;
        file.ok()?.ok()
    }

    /// Opens that file in what the user has for it. Returns why it couldn't.
    pub async fn open_mcp_file(&self) -> Option<String> {
        let servers = self.mcp.clone();
        said(self.done(async move { servers.open_file().await }).await)
    }

    /// Reads the MCP bundle at `path`.
    pub async fn read_mcp_bundle(&self, path: String) -> McpBundleReading {
        let servers = self.mcp.clone();
        let read = async move { servers.read_bundle(path.as_ref()).await };
        let read = self.done(read).await;
        match read.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(bundle) => McpBundleReading::Read {
                bundle: Arc::new(McpBundle {
                    settings: vm::settings(&bundle),
                    bundle,
                    servers: self.mcp.clone(),
                    runtime: self.link.handle().clone(),
                }),
            },
            Err(why) => McpBundleReading::Refused { why },
        }
    }
}
