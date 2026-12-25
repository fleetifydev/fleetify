//! What the set-up says, word for word.

use super::providers::{human_list, Offered};
use crate::github::Method;

/// Shown on a button, and what pressing it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub says: &'static str,
    pub is_on: bool,
}

const fn choice(says: &'static str, is_on: bool) -> Choice {
    Choice { says, is_on }
}

pub const ABOUT: &str =
    "Fleet is a single cockpit for every AI coding agent — Claude Code, Codex, Gemini, Grok \
     Build, Kimi, OpenCode, GitHub Copilot, Antigravity, Ollama — plus 10+ API providers (OpenAI, \
     Anthropic, Gemini, DeepSeek, Grok, and more). Shared memory, real cost control, one sidebar.";

pub const PICK: &str =
    "Let's set you up — start with your **workspace** agents and API providers. Pick one or more \
     and I'll verify each is installed and signed in. You can edit any of this later from \
     **Settings**.";

pub const WHICH_FIRST: &str =
    "Since you've got more than one wired up, **which should Fleet drive by default?** I'll fall \
     back to the others when this one isn't a fit (or you can switch per-session).";

pub const ANALYTICS: &str =
    "Last thing — would you help us improve Fleetify? We'd send usage data (which screens, which \
     providers, how long onboarding takes), linked to your account. Never message content, API \
     keys or file paths. You can change this anytime in **Settings → Privacy**.";

pub const ANALYTICS_CHOICES: [Choice; 2] =
    [choice("Sure, help out", true), choice("Not now", false)];

const WHAT_SYNC_SENDS: &str =
    "Your sessions will show up on your fleetify.dev dashboard. To do that, Fleetify sends session \
     titles (the folder name, or a name you typed), project folder names, which agent and model \
     each session uses, the kind of each agent action, token usage and cost, and a heartbeat every \
     minute while it's open, to your account. Never your code, file contents, commands or API keys.";

/// The first word of the user's name.
pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or("there")
}

pub fn welcome(first_name: &str) -> String {
    format!("Welcome aboard, {first_name}.")
}

/// What the user picked, as they say it.
pub fn picked(of: &[&'static Offered]) -> String {
    if of.is_empty() {
        return "No workspace providers".to_owned();
    }
    let names: Vec<_> = of.iter().map(|one| one.name.to_owned()).collect();
    human_list(&names)
}

pub fn verifying(of: &[&'static Offered]) -> String {
    match of {
        [one] => format!(
            "Got it — let me verify **{}** end-to-end before we move on, so you don't get a \
             surprise the first time you hit send.",
            one.name
        ),
        _ => format!(
            "Got it — I'll verify your **{} workspace providers** end-to-end so you don't get a \
             surprise the first time you hit send.",
            of.len()
        ),
    }
}

/// The agent the user wants first, as they say it.
pub fn first(of: &Offered, model: Option<&str>) -> String {
    match model {
        Some(model) => format!("{} · {model}", of.name),
        None => of.name.to_owned(),
    }
}

pub fn locked_in(of: &Offered, model: Option<&str>) -> String {
    match model {
        Some(model) => format!(
            "Locked in — **{}** on **{model}** drives by default.",
            of.name
        ),
        None => format!("Locked in — **{}** drives by default.", of.name),
    }
}

/// `login` is who is signed in to GitHub's CLI already.
pub fn github(login: Option<&str>) -> String {
    match login {
        Some(login) => format!(
            "Spotted **@{login}** signed in via your gh CLI. Want Fleet to use that account for \
             PRs and repo context, or connect another one?"
        ),
        None => "Want to connect **GitHub**? Fleet uses it to pull repo context, draft PRs, and \
                 read issues directly. Totally optional."
            .to_owned(),
    }
}

/// How the user signed in to GitHub, and as whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub by: Method,
    pub login: Option<String>,
}

/// What the user says to GitHub, and what is said to that.
pub fn github_answered(connected: Option<&Connected>) -> (String, String) {
    let Some(Connected { by, login }) = connected else {
        return (
            "Skip — connect later".to_owned(),
            "No problem — you can pick a connection method later. When you click **Create PR**, \
             Fleet will ask which one to use."
                .to_owned(),
        );
    };
    match (by, login) {
        (Method::Cli, Some(login)) => (
            format!("Use GitHub CLI (@{login})"),
            format!(
                "Done — Fleet will drive PRs and repo context through the gh CLI as **@{login}**."
            ),
        ),
        (Method::Cli, None) => (
            "Use GitHub CLI".to_owned(),
            "Done — Fleet will drive PRs and repo context through the gh CLI.".to_owned(),
        ),
        (Method::Oauth, Some(login)) => (
            format!("Connected as @{login}"),
            format!("Got it — signed in as **@{login}** via Fleetify's GitHub link."),
        ),
        (Method::Oauth, None) => (
            "Connected with GitHub".to_owned(),
            "Got it — GitHub OAuth connected.".to_owned(),
        ),
    }
}

pub fn look(first_name: &str) -> String {
    format!(
        "Almost there, {first_name} — pick a look for Fleetify. You can change it any time in \
         **Settings**."
    )
}

/// The question about the dashboard sync. The set-up asks it, and the notice
/// for those who went through the set-up before it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncQuestion {
    pub text: String,
    /// To keep it as it is, and to change it.
    pub choices: [Choice; 2],
}

impl SyncQuestion {
    /// `saved` is what the user chose before, if they did. It is on until then.
    pub fn new(saved: Option<bool>) -> Self {
        let (more, choices) = if saved == Some(false) {
            (
                "Dashboard sync is off. You can keep it off or turn it on.",
                [choice("Keep it off", false), choice("Turn it on", true)],
            )
        } else {
            (
                "It's on by default — you can turn it off now or anytime in **Settings → \
                 Privacy**.",
                [choice("Keep it on", true), choice("Turn it off", false)],
            )
        };
        Self {
            text: format!("{WHAT_SYNC_SENDS} {more}"),
            choices,
        }
    }
}

pub fn sync(first_name: &str, question: &SyncQuestion) -> String {
    format!("One more thing, {first_name}. {}", question.text)
}

pub fn sync_answered(is_on: bool) -> &'static str {
    if is_on {
        "Great — your sessions will appear on your dashboard."
    } else {
        "Dashboard sync is off. You can turn it on anytime in **Settings → Privacy**."
    }
}

pub fn analytics_answered(is_on: bool) -> &'static str {
    if is_on {
        "Thanks — that helps us see what to improve. You can switch it off any time."
    } else {
        "No problem. You can opt in later from **Settings → Privacy** if you change your mind."
    }
}

/// `error` is why a choice about the privacy couldn't be saved.
pub fn not_saved(error: &str) -> String {
    format!("I couldn't save that choice: {error}")
}

pub fn all_done(first_name: &str) -> String {
    format!("That's the lot, {first_name}. Hit **Enter Fleet** whenever you're ready.")
}
