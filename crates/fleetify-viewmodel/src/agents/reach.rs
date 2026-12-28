//! What an agent's commands can reach (`chat/sandbox-control.tsx`), and which of
//! its tools it asks for (`chat/tool-matrix-editor.tsx`), for an agent that can
//! be told either.

use fleetify_client::protocol::Session;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::modes::Permission;
use super::Agent;

/// The tools that an agent can be given rules for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToolMatrix {
    pub tools: Vec<String>,
    /// What can be said of each: `allow`, `ask`, `deny`.
    pub decisions: Vec<String>,
    /// Its own rules know patterns.
    #[serde(default)]
    pub supports_glob: bool,
}

/// What the commands of a session's agent can reach.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Sandbox {
    /// What its button says.
    pub says: String,
    pub hint: String,
    /// It is only on or off: whether it is on.
    pub is_on: Option<bool>,
    pub options: Vec<SandboxOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SandboxOption {
    pub id: String,
    pub label: String,
    pub is_on: bool,
}

impl Sandbox {
    /// What a press on the button sets, where it is only on or off.
    pub fn turned(&self) -> Option<&'static str> {
        self.is_on.map(|is_on| if is_on { "off" } else { "on" })
    }
}

/// The rules of a session for the tools of its agent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ToolRules {
    /// One of them isn't as usual.
    pub is_any_set: bool,
    pub tools: Vec<ToolRule>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ToolRule {
    pub tool: String,
    pub options: Vec<ToolOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ToolOption {
    /// None leaves it to the agent.
    pub decision: Option<String>,
    pub label: String,
    pub is_on: bool,
}

/// The rules of a session that has none.
pub const NO_RULES: &str = "{}";

/// What can be said of the sandbox of `session`. None for an agent without one.
pub fn sandbox(agents: &[Agent], session: &Session) -> Option<Sandbox> {
    let agent = agents.iter().find(|agent| agent.spec.id == session.tool)?;
    let options = match &agent.capabilities.permission {
        Permission::ApprovalSandbox { sandboxes, .. } => sandboxes,
        Permission::Modes { sandbox, .. } => sandbox.as_ref()?,
        Permission::None => return None,
    };
    let now = session.sandbox.as_deref();
    let is_switch = matches!(&**options, [_, _])
        && ["off", "on"]
            .iter()
            .all(|is| options.iter().any(|one| one == is));
    if is_switch {
        let is_on = now == Some("on");
        return Some(Sandbox {
            says: format!("Sandbox {}", if is_on { "on" } else { "off" }),
            hint: format!("Sandbox: {}", if is_on { "On" } else { "Off" }),
            is_on: Some(is_on),
            options: Vec::new(),
        });
    }
    let now = now.or(options.first().map(String::as_str))?;
    let says = format!("Sandbox: {}", label(now));
    Some(Sandbox {
        hint: says.clone(),
        says,
        is_on: None,
        options: options
            .iter()
            .map(|id| SandboxOption {
                label: label(id).to_owned(),
                is_on: id == now,
                id: id.clone(),
            })
            .collect(),
    })
}

fn label(id: &str) -> &str {
    match id {
        "read-only" => "Read-only",
        "workspace-write" => "Workspace write",
        "danger-full-access" => "Full access",
        "off" => "Off",
        "on" => "On",
        id => id,
    }
}

/// The rules of `session`. None for an agent that takes none.
pub fn tool_rules(agents: &[Agent], session: &Session) -> Option<ToolRules> {
    let agent = agents.iter().find(|agent| agent.spec.id == session.tool)?;
    let matrix = agent.capabilities.tool_matrix.as_ref()?;
    let rules = read(session.tool_overrides.as_deref());
    let tools = matrix.tools.iter().map(|tool| {
        let now = rules.get(tool).and_then(Value::as_str);
        let option = |decision: Option<&String>| ToolOption {
            label: decision.map_or_else(|| "Default".to_owned(), |id| crate::js::capitalised(id)),
            is_on: decision.map(String::as_str) == now,
            decision: decision.cloned(),
        };
        let decisions = matrix.decisions.iter().map(Some);
        ToolRule {
            tool: tool.clone(),
            options: std::iter::once(None).chain(decisions).map(option).collect(),
        }
    });
    Some(ToolRules {
        is_any_set: !rules.is_empty(),
        tools: tools.collect(),
        note: matrix
            .supports_glob
            .then(|| "Tool names; glob patterns supported by the agent.".to_owned()),
    })
}

/// The rules of a session, which had `rules`, once that for `tool` is another.
pub fn with_rule(rules: Option<&str>, tool: &str, decision: Option<&str>) -> String {
    let mut rules = read(rules);
    match decision {
        Some(decision) => {
            rules.insert(tool.to_owned(), decision.into());
        }
        None => {
            rules.remove(tool);
        }
    }
    Value::Object(rules).to_string()
}

fn read(rules: Option<&str>) -> Map<String, Value> {
    let rules = rules.and_then(|rules| serde_json::from_str(rules).ok());
    rules.unwrap_or_default()
}
