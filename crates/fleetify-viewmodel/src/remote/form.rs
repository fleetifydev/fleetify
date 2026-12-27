//! What is filled in to add or change a server
//! (`settings/remote/connection-form.ts`).

use fleetify_client::protocol::{ServerMode, ServerPolicy, ServerSetup};
use serde_json::{Map, Value};

/// Where a server's address comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A `Host` of `~/.ssh/config`.
    Config,
    /// The fields.
    Typed,
}

impl Source {
    pub const ALL: [(Self, &'static str); 2] = [
        (Self::Config, "From SSH config"),
        (Self::Typed, "Enter details"),
    ];
}

/// The form, as it is filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    pub source: Source,
    pub alias: String,
    pub host: String,
    pub user: String,
    pub port: String,
    pub key_file: String,
    pub folder: String,
    pub mode: ServerMode,
    pub policy: ServerPolicy,
    pub sends_keys: bool,
}

impl Form {
    /// For a new server, at a host of the ssh config where there is an
    /// `alias`.
    pub fn new(alias: Option<&str>) -> Self {
        let named = alias.unwrap_or_default().to_owned();
        Self {
            name: named.clone(),
            source: if alias.is_some() {
                Source::Config
            } else {
                Source::Typed
            },
            alias: named,
            host: String::new(),
            user: String::new(),
            port: String::new(),
            key_file: String::new(),
            folder: String::new(),
            mode: ServerMode::Run,
            policy: ServerPolicy::Ask,
            sends_keys: false,
        }
    }

    /// To change a saved server.
    pub fn of(saved: &ServerSetup) -> Self {
        let text = |field: &Option<String>| field.clone().unwrap_or_default();
        Self {
            name: saved.name.clone(),
            source: if saved.ssh_alias.is_some() {
                Source::Config
            } else {
                Source::Typed
            },
            alias: text(&saved.ssh_alias),
            host: text(&saved.host),
            user: text(&saved.user),
            port: saved.port.map(|port| port.to_string()).unwrap_or_default(),
            key_file: text(&saved.identity_file),
            folder: text(&saved.default_path),
            mode: saved.default_mode,
            policy: saved.policy,
            sends_keys: saved.forward_api_keys,
        }
    }

    /// The server it describes.
    ///
    /// # Errors
    ///
    /// What to say of a port that is none. No port is ssh's own.
    pub fn setup(&self) -> Result<ServerSetup, &'static str> {
        const NO_PORT: &str = "Ports run from 1 to 65535.";
        let is_typed = self.source == Source::Typed;
        // A host of the ssh config has its user, port and key there.
        let typed = |field: &str| filled(field).filter(|_| is_typed);
        let port = match typed(&self.port) {
            Some(port) => {
                let is_number = port.bytes().all(|byte| byte.is_ascii_digit());
                let port = port.parse().ok().filter(|port| is_number && *port > 0);
                Some(port.ok_or(NO_PORT)?)
            }
            None => None,
        };
        Ok(ServerSetup {
            name: self.name.trim().to_owned(),
            ssh_alias: filled(&self.alias).filter(|_| !is_typed),
            host: typed(&self.host),
            user: typed(&self.user),
            port,
            identity_file: typed(&self.key_file),
            default_path: filled(&self.folder),
            default_mode: self.mode,
            policy: self.policy,
            forward_api_keys: self.sends_keys,
        })
    }
}

fn filled(field: &str) -> Option<String> {
    let field = field.trim();
    (!field.is_empty()).then(|| field.to_owned())
}

/// The fields in which `new` differs from what is `saved`.
pub fn changes(new: &ServerSetup, saved: &ServerSetup) -> Map<String, Value> {
    let [mut new, saved] = [new, saved].map(fields);
    new.retain(|name, value| saved.get(name) != Some(value));
    new
}

fn fields(setup: &ServerSetup) -> Map<String, Value> {
    match serde_json::to_value(setup) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

/// Whether ssh reaches the same server with both.
pub fn is_same_place(one: &ServerSetup, other: &ServerSetup) -> bool {
    if one.ssh_alias.is_some() || other.ssh_alias.is_some() {
        return one.ssh_alias == other.ssh_alias;
    }
    let place = |setup: &ServerSetup| {
        let ServerSetup {
            host,
            user,
            port,
            identity_file,
            ..
        } = setup.clone();
        (host, user, port, identity_file)
    };
    place(one) == place(other)
}
