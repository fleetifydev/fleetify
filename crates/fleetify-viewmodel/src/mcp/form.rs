//! What is filled in to add or change an MCP server
//! (`settings/mcp-edit-dialog.tsx`).

use fleetify_client::protocol::McpServer;
use serde_json::{json, Map, Value};

use crate::js::{text, trim};

/// How an agent reaches a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stdio,
    Http,
    Sse,
    Ws,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Stdio, Self::Http, Self::Sse, Self::Ws];

    pub fn name(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
            Self::Ws => "ws",
        }
    }

    /// What `config` says. The backend starts what says nothing.
    pub fn of(config: &Value) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|kind| config["type"] == kind.name())
            .unwrap_or(Self::Stdio)
    }
}

/// How the app signs in to a server that wants it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// It finds out how, and registers itself.
    Automatic,
    /// With a client that the user registered.
    Own,
}

/// The form, as it is filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    pub kind: Kind,
    pub command: String,
    /// One on each line.
    pub args: String,
    pub env: Vec<(String, String)>,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub sign_in: SignIn,
    pub client_id: String,
    pub client_secret: String,
    pub metadata_url: String,
    /// A command that prints more headers.
    pub helper: String,
    /// The tools that run without asking.
    pub unasked: Vec<String>,
    pub is_on: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: Kind::Stdio,
            command: String::new(),
            args: String::new(),
            env: Vec::new(),
            url: String::new(),
            headers: Vec::new(),
            sign_in: SignIn::Automatic,
            client_id: String::new(),
            client_secret: String::new(),
            metadata_url: String::new(),
            helper: String::new(),
            unasked: Vec::new(),
            is_on: true,
        }
    }
}

impl Form {
    /// To change a saved server.
    pub fn of(server: &McpServer) -> Self {
        let config = &server.config;
        let kind = Kind::of(config);
        let mut form = Self {
            name: server.name.clone(),
            kind,
            unasked: texts(&config["autoApprove"]),
            is_on: config["disabled"] != true,
            ..Self::default()
        };
        if kind == Kind::Stdio {
            form.command = text(&config["command"]);
            form.args = texts(&config["args"]).join("\n");
            form.env = pairs(&config["env"]);
            return form;
        }
        form.url = text(&config["url"]);
        form.headers = pairs(&config["headers"]);
        form.helper = text(&config["headersHelper"]);
        let oauth = &config["oauth"];
        if is_own_client(oauth) {
            form.sign_in = SignIn::Own;
            form.client_id = text(&oauth["client_id"]);
            form.client_secret = text(&oauth["client_secret"]);
            form.metadata_url = text(&oauth["auth_server_metadata_url"]);
        }
        form
    }

    /// What to save, in place of `saved` where it changes a server.
    ///
    /// # Errors
    ///
    /// What to say of what is missing or wrong.
    pub fn config(&self, saved: Option<&Value>) -> Result<Map<String, Value>, &'static str> {
        const NO_NAME: &str = "Name must be 2–48 chars, lowercase letters/digits/_/-";
        // The name of a saved one can't be changed, whatever it is.
        if saved.is_none() && !is_name(&self.name) {
            return Err(NO_NAME);
        }
        // What the form doesn't show stays: a sign-in that was found, what a
        // plugin wrote there.
        let mut config = saved
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        config.insert("type".to_owned(), self.kind.name().into());
        if self.kind == Kind::Stdio {
            self.fill_command(&mut config)?;
        } else {
            self.fill_address(&mut config, saved)?;
        }
        set(&mut config, "disabled", (!self.is_on).then(|| true.into()));
        let unasked = (!self.unasked.is_empty()).then(|| self.unasked.clone().into());
        set(&mut config, "autoApprove", unasked);
        Ok(config)
    }

    fn fill_command(&self, config: &mut Map<String, Value>) -> Result<(), &'static str> {
        let command = filled(&self.command).ok_or("Command is required")?;
        for of_an_address in ["url", "headers", "oauth", "headersHelper"] {
            config.remove(of_an_address);
        }
        let args: Vec<_> = self.args.split('\n').filter_map(filled).collect();
        config.insert("command".to_owned(), command.into());
        config.insert("args".to_owned(), args.into());
        config.insert("env".to_owned(), record(&self.env));
        Ok(())
    }

    fn fill_address(
        &self,
        config: &mut Map<String, Value>,
        saved: Option<&Value>,
    ) -> Result<(), &'static str> {
        const NO_CLIENT: &str = "Client ID is required for your own OAuth client";
        const NO_METADATA: &str =
            "The authorization server's metadata URL must start with https://";
        let url = filled(&self.url).ok_or("URL is required")?;
        for of_a_command in ["command", "args", "env"] {
            config.remove(of_a_command);
        }
        config.insert("url".to_owned(), url.into());
        config.insert("headers".to_owned(), record(&self.headers));
        if self.sign_in == SignIn::Own {
            let id = filled(&self.client_id).ok_or(NO_CLIENT)?;
            let metadata = filled(&self.metadata_url).filter(|url| url.starts_with("https://"));
            let metadata = metadata.ok_or(NO_METADATA)?;
            let mut oauth = json!({ "client_id": id, "auth_server_metadata_url": metadata });
            if let Some(secret) = filled(&self.client_secret) {
                oauth["client_secret"] = secret.into();
            }
            config.insert("oauth".to_owned(), oauth);
        } else if saved.is_some_and(|saved| is_own_client(&saved["oauth"])) {
            // The app has to find out anew.
            config.remove("oauth");
        }
        set(
            config,
            "headersHelper",
            filled(&self.helper).map(Value::from),
        );
        Ok(())
    }
}

/// Whether `oauth` names a client of the user's, not one that the app
/// registered.
fn is_own_client(oauth: &Value) -> bool {
    ["auth_server_metadata_url", "client_secret"]
        .iter()
        .any(|name| !text(&oauth[*name]).is_empty())
}

fn is_name(name: &str) -> bool {
    let is_plain = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let bytes = name.as_bytes();
    (2..=48).contains(&bytes.len())
        && is_plain(&bytes[0])
        && bytes
            .iter()
            .all(|byte| is_plain(byte) || b"_-".contains(byte))
}

fn set(config: &mut Map<String, Value>, name: &str, value: Option<Value>) {
    match value {
        Some(value) => config.insert(name.to_owned(), value),
        None => config.remove(name),
    };
}

fn filled(field: &str) -> Option<String> {
    let field = trim(field);
    (!field.is_empty()).then(|| field.to_owned())
}

fn texts(list: &Value) -> Vec<String> {
    list.as_array().into_iter().flatten().map(text).collect()
}

fn pairs(record: &Value) -> Vec<(String, String)> {
    let record = record.as_object().into_iter().flatten();
    record
        .map(|(name, value)| (name.clone(), text(value)))
        .collect()
}

/// Of two with the same name, the later one holds.
fn record(pairs: &[(String, String)]) -> Value {
    let pairs = pairs
        .iter()
        .filter_map(|(name, value)| Some((filled(name)?, Value::from(value.clone()))));
    Value::Object(pairs.collect())
}
