//! How the agents and providers of the settings stand
//! (`settings/agents/agent-card.tsx`, `settings/models/*.tsx`,
//! `hooks/use-provider-health.ts`).

use std::collections::HashMap;

use fleetify_client::protocol::{Account, KeyCheck, ScannedAgent};

use super::sign_in::SignIn;
use crate::agents::{Agent, KnownModel};
use crate::js;

/// The colour of a state's dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    /// There is something to set up.
    Idle,
    Bad,
    /// It isn't known yet.
    Pending,
}

/// How an agent or a provider stands, in a few words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub tone: Tone,
    pub text: String,
    /// The user waits for it.
    pub is_busy: bool,
}

impl Standing {
    pub fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            tone,
            text: text.into(),
            is_busy: false,
        }
    }
}

/// What was found of the agents on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// By their IDs. `None` until there was an answer; what was found before
    /// stays when a later scan fails.
    pub agents: Option<HashMap<String, ScannedAgent>>,
    pub is_running: bool,
    /// None was ever answered.
    pub has_failed: bool,
}

impl Scan {
    pub fn of(&self, agent: &str) -> Option<&ScannedAgent> {
        self.agents.as_ref()?.get(agent)
    }
}

/// How an agent stands. `sign_in` is that of its own login.
pub fn agent_standing(scan: &Scan, agent: &str, sign_in: Option<&SignIn>) -> Standing {
    if sign_in.is_some_and(SignIn::is_running) {
        return Standing {
            is_busy: true,
            ..Standing::new(Tone::Pending, "Signing in…")
        };
    }
    let (tone, text) = match scan.of(agent) {
        None if scan.has_failed => (Tone::Idle, "Couldn't check"),
        None => (Tone::Idle, "Checking…"),
        Some(agent) if !agent.installed => (Tone::Idle, "Not installed"),
        Some(agent) if !agent.authenticated => (Tone::Bad, "Sign in required"),
        Some(agent) if agent.auth_required => (Tone::Good, "Signed in"),
        Some(_) => (Tone::Good, "Ready"),
    };
    Standing::new(tone, text)
}

/// What an agent wants typed in its own window to sign in, once it runs.
pub fn typed_to_sign_in(agent: &str) -> Option<&'static str> {
    match agent {
        "qwen-code" => Some("/auth"),
        "pi-agent" => Some("/login"),
        _ => None,
    }
}

/// Whether a provider says itself which models it has, once it is reached.
pub fn lists_its_models(provider: &str) -> bool {
    matches!(provider, "openrouter" | "cloudflare-workers-ai")
}

/// How a provider answers with its key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeyHealth {
    #[default]
    NoKey,
    Testing,
    Ok {
        latency_ms: u64,
    },
    Failed {
        code: Option<String>,
    },
}

impl KeyHealth {
    /// As the backend answered. It says nothing about a key it hasn't tried.
    pub fn from_check(check: Option<&KeyCheck>, has_key: bool) -> Self {
        match check {
            None if has_key => Self::Testing,
            None | Some(KeyCheck::NoKey) => Self::NoKey,
            Some(KeyCheck::Ok { latency_ms, .. }) => Self::Ok {
                latency_ms: *latency_ms,
            },
            Some(KeyCheck::Failed { code, .. }) => Self::Failed { code: code.clone() },
        }
    }

    pub fn standing(&self) -> Standing {
        match self {
            Self::NoKey => Standing::new(Tone::Idle, "Not connected"),
            Self::Testing => Standing::new(Tone::Pending, "Testing…"),
            Self::Ok { latency_ms } => {
                Standing::new(Tone::Good, format!("Connected · {latency_ms}ms"))
            }
            Self::Failed { code } => {
                let code = code.as_deref().unwrap_or("?");
                Standing::new(Tone::Bad, format!("Error · {code}"))
            }
        }
    }
}

/// How Cloudflare stands. It isn't asked: its token was tried when it was
/// saved.
pub fn cloudflare_standing(tile: &Agent) -> Standing {
    match (tile.has_key, tile.connected) {
        (true, true) => Standing::new(Tone::Good, "Connected"),
        (true, false) => Standing::new(Tone::Idle, "Disabled"),
        (false, _) => Standing::new(Tone::Idle, "Not connected"),
    }
}

/// What a key that was tried says.
pub fn try_standing(answer: &serde_json::Value) -> Standing {
    if answer["ok"] == true {
        let latency = answer["latency_ms"].as_u64().unwrap_or_default();
        let models = answer["model_count"].as_u64().filter(|count| *count > 0);
        let models = models.map(|count| format!(" · {count} models"));
        return Standing::new(
            Tone::Good,
            format!("✓ {latency}ms{}", models.unwrap_or_default()),
        );
    }
    let code = answer["code"].as_str().unwrap_or("?");
    let error = answer["error"].as_str().filter(|error| !error.is_empty());
    let error = error.map(|error| format!(" — {error}"));
    Standing::new(Tone::Bad, format!("{code}{}", error.unwrap_or_default()))
}

/// How far the installation of Ollama is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installing {
    Installer,
    /// Ollama is there, or is being installed in the browser, and has to start.
    Daemon {
        in_browser: bool,
    },
    TimedOut {
        in_browser: bool,
    },
}

impl OllamaHealth {
    /// Whether there is something to see in its card at once.
    pub fn opens(&self) -> bool {
        matches!(self, Self::Running(_) | Self::Installing(_))
    }
}

impl Installing {
    pub fn in_browser(self) -> bool {
        match self {
            Self::Installer => false,
            Self::Daemon { in_browser } | Self::TimedOut { in_browser } => in_browser,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OllamaHealth {
    #[default]
    Looking,
    Missing,
    Installing(Installing),
    /// It is there, with this many models.
    Running(usize),
    Failed(String),
}

/// What the endpoint thinks of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyWanted {
    Missing,
    Refused,
}

pub fn ollama_standing(health: &OllamaHealth, key: Option<KeyWanted>) -> Standing {
    let (tone, text) = match (key, health) {
        (Some(KeyWanted::Refused), _) => (Tone::Bad, "Key rejected"),
        (Some(KeyWanted::Missing), _) => (Tone::Idle, "Needs API key"),
        (None, OllamaHealth::Looking) => (Tone::Pending, "Detecting…"),
        (None, OllamaHealth::Missing) => (Tone::Idle, "Not connected"),
        (None, OllamaHealth::Installing(at)) => {
            let text = match at {
                Installing::Installer => "Installing…",
                Installing::Daemon { .. } => "Starting Ollama…",
                Installing::TimedOut { .. } => "Install timed out",
            };
            (Tone::Pending, text)
        }
        (None, OllamaHealth::Running(_)) => (Tone::Good, "Connected"),
        (None, OllamaHealth::Failed(_)) => (Tone::Bad, "Error"),
    };
    Standing::new(tone, text)
}

/// `n` bytes, short: `4.7 GB`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut amount = n as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    let digits = if amount >= 10.0 { 0 } else { 1 };
    format!("{amount:.digits$} {}", UNITS[unit])
}

/// The models of `models` that fit `query`, in the groups the catalogue has
/// them in. A provider with none has one, without a name.
pub fn grouped<'a>(models: &'a [KnownModel], query: &str) -> Vec<(&'a str, Vec<&'a KnownModel>)> {
    let query = js::trim(query).to_lowercase();
    let mut groups: Vec<(&str, Vec<&KnownModel>)> = Vec::new();
    let fits = |text: &str| text.to_lowercase().contains(&query);
    for model in models.iter().filter(|m| fits(&m.id) || fits(&m.label)) {
        let name = model.group.as_deref().unwrap_or_default();
        match groups.iter_mut().find(|(known, _)| *known == name) {
            Some((_, of)) => of.push(model),
            None => groups.push((name, vec![model])),
        }
    }
    groups
}

/// The models that are on in the picker once `model` is turned over. `on` are
/// those the user picked, none for all of `models`.
pub fn turned_over(on: &[String], models: &[KnownModel], model: &str) -> Vec<String> {
    let mut on: Vec<String> = if on.is_empty() {
        models.iter().map(|model| model.id.clone()).collect()
    } else {
        on.to_vec()
    };
    let had = on.len();
    on.retain(|id| id != model);
    if on.len() == had {
        on.push(model.to_owned());
    }
    on
}

/// Whether the user can delete `account`: the agent's own login, and the
/// folders of other logins that were found, aren't the app's.
pub fn is_managed(account: &Account) -> bool {
    !account.system && !account.id.starts_with("dir:")
}

/// What stands in for an account's picture.
pub fn initial(label: &str) -> String {
    let first = js::trim(label).chars().next();
    first.map_or_else(|| "?".to_owned(), |c| c.to_uppercase().to_string())
}

/// What is said under an account's name.
pub fn account_detail(account: &Account, is_signing_in: bool) -> Option<String> {
    let detail = account.detail.as_deref().filter(|text| !text.is_empty());
    let state = match (is_signing_in, account.authenticated) {
        (true, _) => Some("signing in…"),
        (false, false) => Some("not signed in"),
        (false, true) => None,
    };
    match (detail, state) {
        (Some(detail), Some(state)) => Some(format!("{detail} · {state}")),
        (None, Some(state)) => Some(js::capitalised(state)),
        (detail, None) => detail.map(str::to_owned),
    }
}

/// Why something didn't work, as `answer` says, or `otherwise` where it
/// doesn't.
pub fn why(answer: &serde_json::Value, otherwise: &str) -> String {
    let why = answer["error"].as_str().filter(|why| !why.is_empty());
    why.unwrap_or(otherwise).to_owned()
}

/// How to install an agent in a terminal: as the scan has it, else the
/// catalogue.
pub fn install_hint(agent: &Agent, found: Option<&ScannedAgent>) -> Option<String> {
    let found = found.and_then(|found| found.install_hint.as_ref());
    hint(found, agent.spec.install_hint.as_ref())
}

/// How to sign an agent in in a terminal: as the scan has it, else the
/// catalogue.
pub fn login_hint(agent: &Agent, found: Option<&ScannedAgent>) -> Option<String> {
    let found = found.and_then(|found| found.login_hint.as_ref());
    hint(found, agent.spec.login_hint.as_ref())
}

fn hint(found: Option<&String>, known: Option<&String>) -> Option<String> {
    let some = |hint: &&String| !hint.is_empty();
    found.filter(some).or(known.filter(some)).cloned()
}
