//! How the servers of a plugin stand that the user signs in to
//! (`detail/PluginConnections.tsx`).

use std::collections::{HashMap, HashSet};

use fleetify_client::protocol::{McpProbe, McpServer, McpStatus};
use serde_json::Value;

use crate::mcp::{Kind, McpServers};

/// How a server stands, as far as a sign-in goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// Somebody looks, or is about to.
    Checking,
    Connected,
    /// The user has to sign in to it.
    SignedOut,
    Unreachable,
}

impl Connection {
    pub fn of(probe: &McpProbe) -> Self {
        match probe.status {
            McpStatus::Connected => Self::Connected,
            McpStatus::AuthNeeded => Self::SignedOut,
            McpStatus::Failed => Self::Unreachable,
            McpStatus::Checking | McpStatus::Unknown => Self::Checking,
        }
    }
}

/// Whether a server is somewhere else: only those are signed in to.
pub fn is_remote(server: &McpServer) -> bool {
    Kind::of(&server.config) != Kind::Stdio
}

/// Whether a server is GitHub's, which the app itself is signed in to.
pub fn uses_github(server: &McpServer) -> bool {
    is_remote(server) && server.config["auth"]["provider"] == "github"
}

/// Whether the page shows how a server stands: when it wants a sign-in, or had
/// one.
pub fn is_offered(server: &McpServer, connection: Connection) -> bool {
    let config = &server.config;
    let has = |value: &Value| match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        _ => true,
    };
    let signs_in = has(&config["auth"]["provider"]) || has(&config["oauth"]);
    is_remote(server) && (signs_in || connection == Connection::SignedOut)
}

/// Which of its servers a part of the page wants to have looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    All,
    /// Those that nobody has looked at since the backend started.
    Unknown,
}

/// The sign-ins of the plugins' servers, for as long as their page shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignIns {
    /// How each server stood when it was last known: that shows until it is
    /// known again.
    settled: HashMap<String, McpProbe>,
    /// The servers to look at once they are listed.
    wanted: HashMap<String, Wanted>,
    /// The servers that the user signs in to in the browser.
    pub signing: HashSet<String>,
    /// Those that somebody waits for the backend for.
    pub busy: HashSet<String>,
    pub errors: HashMap<String, String>,
}

/// A server that a plugin's page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInRow {
    pub name: String,
    /// The app itself is signed in to it, as GitHub's.
    pub is_github: bool,
    pub connection: Connection,
    /// What was wrong with it.
    pub why: Option<String>,
    pub is_busy: bool,
    /// The user is at it, in the browser.
    pub is_waiting: bool,
}

/// What a plugin's row has for its servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowSignIn {
    /// The user is at one of them, in the browser.
    Waiting,
    /// Why nothing is known of any server.
    Unknown(String),
    /// The first that they have to sign in to.
    Connect {
        server: String,
        is_github: bool,
        /// What went wrong the last time.
        error: Option<String>,
    },
}

impl SignIns {
    /// Has these servers looked at once they are listed.
    pub fn want(&mut self, servers: &[String], wanted: Wanted) {
        for name in servers {
            let known = self.wanted.entry(name.clone()).or_insert(wanted);
            if wanted == Wanted::All {
                *known = wanted;
            }
        }
    }

    /// Takes note of how the `servers` stand now. Gives those that are to be
    /// looked at, and says whether the page shows something else for it.
    pub fn follow(&mut self, servers: &McpServers) -> (Vec<String>, bool) {
        let mut looked_at = Vec::new();
        let mut is_new = false;
        for server in servers.all() {
            let is_settled = Connection::of(&server.status) != Connection::Checking;
            if is_settled && self.settled.get(&server.name) != Some(&server.status) {
                self.settled
                    .insert(server.name.clone(), server.status.clone());
                is_new = true;
            }
            // One that is being looked at already needs no more.
            if server.status.status == McpStatus::Checking {
                continue;
            }
            let wanted = self.wanted.remove(&server.name);
            let is_wanted = wanted.is_some_and(|wanted| wanted == Wanted::All || !is_settled);
            if is_wanted && is_remote(server) {
                looked_at.push(server.name.clone());
            }
        }
        (looked_at, is_new)
    }

    fn standing<'a>(&'a self, server: &'a McpServer) -> &'a McpProbe {
        if Connection::of(&server.status) == Connection::Checking {
            self.settled.get(&server.name).unwrap_or(&server.status)
        } else {
            &server.status
        }
    }

    /// Those of a plugin's servers, by their `names`, that are somewhere else.
    pub fn rows(&self, servers: &McpServers, names: &[String]) -> Vec<SignInRow> {
        let servers = servers.all().iter();
        let servers = servers.filter(|server| names.contains(&server.name));
        servers
            .filter_map(|server| {
                let probe = self.standing(server);
                let connection = Connection::of(probe);
                let (name, is_busy) = (server.name.clone(), self.busy.contains(&server.name));
                is_offered(server, connection).then(|| SignInRow {
                    is_github: uses_github(server),
                    connection,
                    why: probe.error.clone(),
                    is_busy,
                    is_waiting: self.signing.contains(&name) && !is_busy,
                    name,
                })
            })
            .collect()
    }

    /// The same for the row of a plugin: only where one of them needs the user.
    /// `error` is why nothing is known of any server.
    pub fn of_row(
        &self,
        servers: &McpServers,
        names: &[String],
        error: Option<&str>,
    ) -> Option<RowSignIn> {
        let is_at_it = |name: &String| self.signing.contains(name) && !self.busy.contains(name);
        if names.iter().any(is_at_it) {
            return Some(RowSignIn::Waiting);
        }
        if let Some(why) = error.filter(|_| !names.is_empty()) {
            return Some(RowSignIn::Unknown(why.to_owned()));
        }
        let mut rows = self.rows(servers, names).into_iter();
        let first = rows.find(|row| row.connection == Connection::SignedOut)?;
        Some(RowSignIn::Connect {
            error: self.errors.get(&first.name).cloned(),
            is_github: first.is_github,
            server: first.name,
        })
    }
}
