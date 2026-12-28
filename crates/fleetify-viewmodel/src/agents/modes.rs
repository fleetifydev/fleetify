//! What an agent may do without asking (`lib/capabilities.ts`,
//! `lib/mode-look.ts`, `lib/permission-modes.ts`).

use std::borrow::Cow;

use serde::Deserialize;

use super::Agent;
use crate::remote::run::ModeCap;

/// The ways an agent can be told how much to ask.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Permission {
    /// One of these.
    Modes {
        modes: Vec<Mode>,
        /// What its commands can reach, for one that can be told that too.
        #[serde(default)]
        sandbox: Option<Vec<String>>,
    },
    /// When it asks, and what its commands can reach, each on its own.
    ApprovalSandbox {
        approvals: Vec<String>,
        sandboxes: Vec<String>,
    },
    /// It runs nothing that would need asking.
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Mode {
    pub id: String,
    pub label: String,
}

impl Mode {
    fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
        }
    }

    /// The mode in a word, for where there is little room.
    pub fn word(&self) -> Cow<'_, str> {
        word(&self.id).map_or_else(|| self.label.as_str().into(), Into::into)
    }

    /// As [`word`](Self::word), but no more than one word of a mode unknown
    /// here.
    pub fn short(&self) -> Cow<'_, str> {
        let first = || self.label.split_whitespace().next().unwrap_or_default();
        word(&self.id).unwrap_or_else(first).into()
    }

    pub fn tone(&self) -> Tone {
        tone(&self.id)
    }
}

/// How a mode is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "ModeTone"))]
pub enum Tone {
    /// It asks.
    Neutral,
    /// It edits without asking.
    Violet,
    /// It only plans.
    Teal,
    /// It decides by itself when to ask.
    Amber,
    /// It never asks.
    Red,
}

fn word(id: &str) -> Option<&'static str> {
    Some(match id {
        "default" | "untrusted" => "Ask",
        "acceptEdits" => "Edits",
        "plan" => "Plan",
        "auto" => "Auto",
        "bypassPermissions" => "Bypass",
        "on-request" => "On request",
        "never" => "Never ask",
        "build" => "Build",
        _ => return None,
    })
}

fn tone(id: &str) -> Tone {
    match id {
        id if is_loud(id) => Tone::Red,
        "acceptEdits" | "build" => Tone::Violet,
        "plan" => Tone::Teal,
        "auto" => Tone::Amber,
        _ => Tone::Neutral,
    }
}

/// Whether an agent in the mode `id` runs commands without asking. Such a mode
/// is off until the user allows it in the settings.
pub fn is_loud(id: &str) -> bool {
    matches!(
        id,
        "bypassPermissions"
            | "dangerouslySkipPermissions"
            | "yolo"
            | "autopilot"
            | "always-proceed"
            | "never"
            | "danger-full-access"
    )
}

/// Whether the mode `id` can be picked, given what the settings allow.
pub fn is_allowed(id: &str, bypass_allowed: bool) -> bool {
    bypass_allowed || !is_loud(id)
}

/// What the agent `id` can be told. One that the catalogue doesn't list is
/// taken to know the common modes.
pub fn permission_of(agents: &[Agent], id: &str) -> Permission {
    let agent = agents.iter().find(|agent| agent.spec.id == id);
    agent.map_or_else(common, |agent| agent.capabilities.permission.clone())
}

fn common() -> Permission {
    Permission::Modes {
        modes: vec![
            Mode::new("default", "Ask permissions"),
            Mode::new("acceptEdits", "Accept edits"),
            Mode::new("bypassPermissions", "Bypass permissions"),
        ],
        sandbox: None,
    }
}

impl Permission {
    /// The modes to pick from.
    pub fn modes(&self) -> Vec<Mode> {
        match self {
            Self::Modes { modes, .. } => modes.clone(),
            Self::ApprovalSandbox { approvals, .. } => {
                let label = |id| match id {
                    "untrusted" => "Ask every time",
                    "on-request" => "Ask on request",
                    "never" => "Never ask",
                    id => id,
                };
                let modes = approvals.iter();
                modes.map(|id| Mode::new(id, label(id))).collect()
            }
            Self::None => Vec::new(),
        }
    }

    /// The mode a session starts in. Empty for an agent with none.
    pub fn first_mode(&self) -> String {
        current(&self.modes(), "default").map_or_else(String::new, |mode| mode.id.clone())
    }

    /// What `/plan` or `/yolo` sets, if the agent has such a mode.
    pub fn preset(&self, preset: Preset) -> Option<Setting> {
        match self {
            Self::Modes { modes, .. } => {
                let is_it = |mode: &&Mode| match preset {
                    Preset::Plan => mode.id == "plan",
                    Preset::Yolo => is_loud(&mode.id),
                };
                let mode = modes.iter().find(is_it)?;
                Some(Setting {
                    mode: mode.id.clone(),
                    sandbox: None,
                })
            }
            Self::ApprovalSandbox {
                approvals,
                sandboxes,
            } => {
                let sandbox = match preset {
                    Preset::Plan => "read-only",
                    Preset::Yolo => "danger-full-access",
                };
                let has = |all: &[String], id: &str| all.iter().any(|one| one == id);
                (has(approvals, "never") && has(sandboxes, sandbox)).then(|| Setting {
                    mode: "never".to_owned(),
                    sandbox: Some(sandbox.to_owned()),
                })
            }
            Self::None => None,
        }
    }
}

/// What the slash commands for a mode ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Read and plan, change nothing.
    Plan,
    /// Never ask.
    Yolo,
}

/// A mode, with the sandbox that goes with it for an agent that has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub mode: String,
    pub sandbox: Option<String>,
}

/// The one of `modes` a session in the mode `id` shows. An agent that doesn't
/// know the mode shows the one it falls back to.
pub fn current<'a>(modes: &'a [Mode], id: &str) -> Option<&'a Mode> {
    let find = |id: &str| modes.iter().find(|mode| mode.id == id);
    find(id).or_else(|| find("default")).or(modes.first())
}

/// Why a mode can't be picked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "ModeLock"))]
pub struct Lock {
    pub says: String,
    /// The server that the session runs on doesn't allow it. Else the settings
    /// don't, where the user can change that.
    pub is_servers: bool,
}

/// Why `mode` can't be picked, if it can't, given what the settings and the
/// server allow. The one that is on isn't asked about.
pub fn lock(mode: &Mode, bypass_allowed: bool, cap: Option<&ModeCap>) -> Option<Lock> {
    if let Some(cap) = cap.filter(|cap| !cap.allows(&mode.id)) {
        let reason = cap.reason().unwrap_or_default();
        return Some(Lock {
            says: format!("{}: {reason}", mode.label),
            is_servers: true,
        });
    }
    (!is_allowed(&mode.id, bypass_allowed)).then(|| Lock {
        says: format!(
            "{}: turned off. Allow it in Settings → General → Permissions.",
            mode.label
        ),
        is_servers: false,
    })
}

/// What is said under the modes.
pub fn note(cap: Option<&ModeCap>) -> String {
    let reason = cap.and_then(ModeCap::reason);
    reason.unwrap_or_else(|| "Shift+Tab switches from the message box".to_owned())
}

/// The mode after `id` among those that can be picked. `None` when there is
/// no other.
pub fn next<'a>(
    modes: &'a [Mode],
    id: &str,
    bypass_allowed: bool,
    cap: Option<&ModeCap>,
) -> Option<&'a Mode> {
    let usable: Vec<_> = modes
        .iter()
        .filter(|mode| lock(mode, bypass_allowed, cap).is_none())
        .collect();
    if usable.len() < 2 {
        return None;
    }
    let at = usable.iter().position(|mode| mode.id == id);
    usable
        .get(at.map_or(0, |at| at + 1) % usable.len())
        .copied()
}
