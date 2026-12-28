//! The card that signs an agent in, whose turn stopped because it isn't signed in
//! (`components/chat/cli-login-card.tsx`).

use fleetify_client::protocol::LoginKind;

use super::message::CliLogin;
use crate::agents::Lineup;
use crate::js;
use crate::settings::providers::{login_hint, Scan};
use crate::settings::sign_in::SignInKey;

/// How the card signs an agent in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "SignInWay"))]
pub enum Way {
    /// The agent's own login, which the user finishes in the browser.
    Browser,
    /// With the key of a provider whose models it is to run.
    ProviderKey,
    /// With a Gemini API key.
    GeminiKey,
    /// Only by itself, in a terminal.
    Terminal,
}

/// How long a card still says that the user is signed in, while the message goes
/// out.
pub const HOLDS_MS: u64 = 1600;
/// How long it then folds.
pub const FOLDS_MS: u64 = 320;

/// Where a Gemini API key comes from.
pub const GEMINI_KEYS: &str = "https://aistudio.google.com/apikey";

impl CliLogin {
    pub fn way(&self) -> Way {
        match (self.login_kind, &*self.provider) {
            (Some(LoginKind::Browser), _) => Way::Browser,
            (Some(LoginKind::ProviderKey), _) | (None, "hermes-agent") => Way::ProviderKey,
            (Some(LoginKind::ApiKey), _) | (None, "antigravity-sdk") => Way::GeminiKey,
            (Some(LoginKind::Command), _)
            | (None, "opencode" | "qwen-code" | "goose" | "oh-my-pi" | "pi-agent" | "openclaw") => {
                Way::Terminal
            }
            (None, _) => Way::Browser,
        }
    }

    /// Whose sign-in it is.
    pub fn key(&self) -> SignInKey {
        SignInKey::new(&self.provider, self.account_id.as_deref())
    }

    /// Whether the message that waited goes out now.
    pub fn goes_on(&self) -> bool {
        self.signed_in && self.resumed != Some(false)
    }

    /// What the agent said, where the app only helps it sign in.
    pub fn said(&self) -> Option<String> {
        if matches!(self.way(), Way::ProviderKey | Way::GeminiKey) {
            return None;
        }
        let words = agent_words(self.detail.as_deref()?);
        (!words.is_empty()).then(|| words.to_owned())
    }
}

/// What the agent said, without what the app wraps around it: "session/new
/// failed: ACP error -32000: Authentication required" reads "Authentication
/// required".
fn agent_words(detail: &str) -> &str {
    let mut words = detail;
    while let Some(rest) = after_failed(words) {
        words = rest;
    }
    if let Some(code) = cut(words, "ACP error ") {
        let digits = code.strip_prefix('-').unwrap_or(code);
        let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit());
        if let Some(rest) = rest.strip_prefix(": ").filter(|_| rest != digits) {
            words = rest;
        }
    }
    if let Some(rest) = cut(words, "Internal error") {
        let rest = rest.strip_prefix(" — ").or(rest.strip_prefix(": "));
        words = rest.unwrap_or(words);
    }
    js::trim(words)
}

/// What comes after a step's "… failed: " at the start.
fn after_failed(words: &str) -> Option<&str> {
    const FAILED: &str = " failed: ";
    let at = words.to_ascii_lowercase().find(FAILED)?;
    let is_step = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | ' ' | '-');
    let step = &words[..at];
    (!step.is_empty() && step.chars().all(is_step)).then(|| &words[at + FAILED.len()..])
}

/// `words` without `start`, in whatever case it is written.
fn cut<'a>(words: &'a str, start: &str) -> Option<&'a str> {
    let head = words.get(..start.len())?;
    head.eq_ignore_ascii_case(start)
        .then(|| &words[start.len()..])
}

/// What the agent of this ID is called.
pub fn agent_name(agent: &str, lineup: &Lineup) -> String {
    let known = lineup.agents.iter().find(|known| known.spec.id == agent);
    let name = known.map(|known| &known.spec.display_name);
    name.filter(|name| !name.is_empty())
        .map_or_else(|| agent.to_owned(), Clone::clone)
}

/// What signs it in, in a terminal.
pub fn sign_in_command(agent: &str, lineup: &Lineup, scan: &Scan) -> String {
    let known = lineup.agents.iter().find(|known| known.spec.id == agent);
    let hint = known.and_then(|known| login_hint(known, scan.of(agent)));
    hint.unwrap_or_else(|| format!("{agent} auth login"))
}

/// What the card of the agent `name` is called while it waits.
pub fn title(way: Way, name: &str) -> String {
    match way {
        Way::GeminiKey => format!("{name} needs a Gemini API key"),
        Way::ProviderKey => format!("Connect a model provider for {name}"),
        Way::Browser | Way::Terminal => format!("Sign in to {name}"),
    }
}

/// What it says once the user is signed in.
pub fn done(name: &str, goes_on: bool) -> String {
    if goes_on {
        format!("Signed in to {name} — resuming your message…")
    } else {
        format!("Signed in to {name}. Send your message again.")
    }
}
