//! What the settings ask about the agents and providers: whether they are
//! installed, signed in and answering, and their accounts.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::chat::{readable, LoginKind};

/// How a provider answered with its saved key.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeyCheck {
    NoKey,
    Ok {
        #[serde(default)]
        latency_ms: u64,
        #[serde(default)]
        model_count: Option<u64>,
    },
    Failed {
        /// Why, in one word: `HTTP_401`, `TIMEOUT`, …
        #[serde(default)]
        code: Option<String>,
        #[serde(default)]
        message: Option<String>,
    },
}

#[derive(Deserialize)]
pub(crate) struct KeyChecks {
    #[serde(default)]
    pub providers: HashMap<String, KeyCheck>,
}

#[derive(Deserialize)]
pub(crate) struct RoutingModels {
    #[serde(default)]
    pub models: HashMap<String, String>,
}

/// What the backend found of an agent on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScannedAgent {
    pub id: String,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub authenticated: bool,
    /// Whether it does nothing before a sign-in.
    #[serde(default = "yes")]
    pub auth_required: bool,
    /// How to install it, and to sign in, in a terminal.
    #[serde(default)]
    pub install_hint: Option<String>,
    #[serde(default)]
    pub login_hint: Option<String>,
    /// How the app signs it in, where it can.
    #[serde(default)]
    pub login_kind: Option<LoginKind>,
    /// The providers whose keys it takes, for [`LoginKind::ProviderKey`].
    #[serde(default, deserialize_with = "readable")]
    pub key_providers: Vec<KeyProvider>,
}

fn yes() -> bool {
    true
}

/// A provider of models that an agent takes a key of.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeyProvider {
    pub id: String,
    pub label: String,
}

/// Whether an agent is signed in, asked just now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct AgentSignIn {
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub authenticated: bool,
}

/// The Ollama of this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FoundOllama {
    pub running: bool,
    pub installed: bool,
    pub models: Vec<String>,
}

/// What there is on this computer for the providers that aren't agents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FoundProviders {
    pub ollama: FoundOllama,
    /// Whether the environment has a key, by the provider's name in it.
    pub env_keys: HashMap<String, bool>,
}

impl FoundProviders {
    pub fn has_key(&self, name: &str) -> bool {
        self.env_keys.get(name) == Some(&true)
    }
}

/// How an account signs in: with the agent's own login, or a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Cli,
    Http,
}

/// An account of an agent or a provider.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub id: String,
    pub label: String,
    /// Who it is, where that is known: an address, a plan.
    #[serde(default)]
    pub detail: Option<String>,
    pub kind: AccountKind,
    /// Whether new sessions run on it.
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub authenticated: bool,
    /// Whether it is the login the agent has on this computer anyway.
    #[serde(default)]
    pub system: bool,
}

#[derive(Deserialize)]
pub(crate) struct Accounts {
    #[serde(deserialize_with = "readable")]
    pub accounts: Vec<Account>,
}

#[derive(Deserialize)]
pub(crate) struct NewAccount {
    pub account: Account,
}

/// What became of an account that was to be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    Gone,
    /// It is still there: so many sessions use it.
    InUse(u64),
}

/// The body of a refused deletion.
#[derive(Deserialize)]
pub(crate) struct AccountInUse {
    pub error: String,
    pub sessions: u64,
}

/// A model worth pulling into Ollama.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OllamaModel {
    pub id: String,
    #[serde(default)]
    pub note: Option<String>,
    /// The higher, the further up it is listed.
    #[serde(default)]
    pub priority: Option<f64>,
    /// Its sizes.
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub tool_call: Option<bool>,
    #[serde(default)]
    pub reasoning: Option<bool>,
    #[serde(default)]
    pub modalities: Option<Modalities>,
}

/// What a model takes and gives: `text`, `image`, `embedding`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Modalities {
    pub input: Vec<String>,
    pub output: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct OllamaModels {
    #[serde(default, deserialize_with = "readable")]
    pub models: Vec<OllamaModel>,
}

/// Whether Cloudflare takes a token for an account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TokenCheck {
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub error: Option<String>,
}
