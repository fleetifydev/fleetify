//! The MCP servers that every agent gets (`stores/mcp-store.ts`,
//! `settings/mcp-card.tsx`).

mod bundle;
mod form;

use fleetify_client::protocol::{McpProbe, McpServer, McpStatus};
use fleetify_client::ClientError;
use serde_json::Value;

pub use self::bundle::{about, settings, Setting, SettingKind};
pub use self::form::{Form, Kind, SignIn};
use crate::collation::Collation;
use crate::js::text;
use crate::settings::providers::{Standing, Tone};

/// What is known of them, by name.
#[derive(Debug, Clone, Default)]
pub struct McpServers {
    all: Vec<McpServer>,
    is_listed: bool,
}

impl McpServers {
    pub fn all(&self) -> &[McpServer] {
        &self.all
    }

    pub fn get(&self, name: &str) -> Option<&McpServer> {
        self.all.iter().find(|server| server.name == name)
    }

    /// Whether they have been read.
    pub fn is_listed(&self) -> bool {
        self.is_listed
    }

    pub fn list(&mut self, all: Vec<McpServer>, order: &Collation) {
        self.all = all;
        self.is_listed = true;
        self.sort(order);
    }

    /// Takes in one that was saved.
    pub fn keep(&mut self, server: McpServer, order: &Collation) {
        self.all.retain(|known| known.name != server.name);
        self.all.push(server);
        self.sort(order);
    }

    pub fn remove(&mut self, name: &str) {
        self.all.retain(|server| server.name != name);
    }

    /// Says that somebody looks at one now.
    pub fn check(&mut self, name: &str) {
        if let Some(server) = self.find(name) {
            server.status.status = McpStatus::Checking;
        }
    }

    /// Takes in what came of that, or why nothing did.
    pub fn found(&mut self, name: &str, found: Result<McpProbe, String>) {
        let Some(server) = self.find(name) else {
            return;
        };
        match found {
            Ok(probe) => server.status = probe,
            Err(why) => {
                server.status.status = McpStatus::Failed;
                server.status.error = Some(why);
            }
        }
    }

    fn find(&mut self, name: &str) -> Option<&mut McpServer> {
        self.all.iter_mut().find(|server| server.name == name)
    }

    fn sort(&mut self, order: &Collation) {
        self.all.sort_by(|a, b| order.compare(&a.name, &b.name));
    }
}

/// How a server stands. `is_busy` while somebody looks.
pub fn standing(probe: &McpProbe) -> Standing {
    match probe.status {
        McpStatus::Checking => Standing {
            is_busy: true,
            ..Standing::new(Tone::Idle, "Checking…")
        },
        McpStatus::Connected if probe.tool_count > 0 => Standing::new(
            Tone::Good,
            format!("Connected · {} tools", probe.tool_count),
        ),
        McpStatus::Connected => Standing::new(Tone::Good, "Connected"),
        McpStatus::AuthNeeded => Standing::new(Tone::Pending, "Auth needed"),
        McpStatus::Failed => Standing::new(Tone::Bad, "Failed"),
        McpStatus::Unknown => Standing::new(Tone::Idle, "Unknown"),
    }
}

/// Whether the app can sign in to a server.
fn takes_sign_in(server: &McpServer) -> bool {
    matches!(Kind::of(&server.config), Kind::Http | Kind::Sse)
}

/// Whether the user has to sign in to a server, and can.
pub fn needs_sign_in(server: &McpServer) -> bool {
    takes_sign_in(server) && server.status.status == McpStatus::AuthNeeded
}

/// Whether there may be a sign-in to a server to end.
pub fn has_sign_in(server: &McpServer) -> bool {
    takes_sign_in(server) && server.status.status == McpStatus::Connected
}

/// Whether a sign-in to it came to an end, one way or the other.
pub fn is_settled(probe: &McpProbe) -> bool {
    match probe.status {
        McpStatus::Connected | McpStatus::Failed => true,
        // Else the user is still at it.
        McpStatus::AuthNeeded => probe.error.as_ref().is_some_and(|why| !why.is_empty()),
        McpStatus::Checking | McpStatus::Unknown => false,
    }
}

/// What a server runs, or where it is.
pub fn summary(config: &Value) -> String {
    let kind = Kind::of(config);
    let says = Some(text(&config["type"])).filter(|says| !says.is_empty());
    let says = says.unwrap_or_else(|| kind.name().to_owned());
    let what = if kind == Kind::Stdio {
        let args = config["args"].as_array().into_iter().flatten().map(text);
        let words: Vec<_> = [text(&config["command"])].into_iter().chain(args).collect();
        words.join(" ")
    } else {
        text(&config["url"])
    };
    format!("{says} · {what}")
}

/// What to say of a call about MCP servers that didn't work.
pub fn refusal(error: &ClientError) -> String {
    let ClientError::Refused { status, message } = error else {
        return error.to_string();
    };
    let message = message.trim();
    let answer: Value = serde_json::from_str(message).unwrap_or_default();
    let said = ["detail", "message"].map(|name| answer[name].as_str().unwrap_or_default());
    let said = said.into_iter().find(|said| !said.is_empty());
    let plain = (answer.is_null() && !message.is_empty()).then_some(message);
    said.or(plain)
        .map_or_else(|| format!("HTTP {status}"), str::to_owned)
}
