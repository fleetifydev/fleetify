//! A saved remote connection (a server), what the API accepts to create or
//! change one, and the validation both go through.

use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};

// Field-validation regexes: they keep out characters ssh could read as an
// option flag, or a shell as a metacharacter.
pub(crate) fn host_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:-]*$").expect("host_re"))
}
/// `Host` names from `~/.ssh/config`. Beside what [`host_re`] takes
/// (`my_server` included), an alias may start with `_` and hold `+`; unlike
/// a host, it can't hold `:`. Still no leading `-`, whitespace or shell
/// metacharacters.
pub(crate) fn alias_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9._+-]*$").expect("alias_re"))
}
/// No leading `-`: ssh reads `-Jjump@host` as an option, not a user.
pub(crate) fn user_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9._-]*$").expect("user_re"))
}
/// No leading `-` either: a key path that reads as an option (`-F…`,
/// `-oProxyCommand…`) is never what the user meant.
pub(crate) fn ident_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9/_.~][A-Za-z0-9/_.~-]*$").expect("ident_re"))
}

/// Implements `as_str` and `FromStr` for a fieldless enum from one table of
/// variant ↔ wire name, so the two can't drift apart.
macro_rules! wire_names {
    ($ty:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $ty {
            pub fn as_str(self) -> &'static str {
                match self {
                    $($ty::$variant => $name),+
                }
            }
        }
        impl FromStr for $ty {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($name => Ok($ty::$variant),)+
                    other => Err(format!(concat!("unknown ", stringify!($ty), " {:?}"), other)),
                }
            }
        }
    };
}

/// How Fleetify reaches the server. Only SSH for now.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnKind {
    Ssh,
}
wire_names!(ConnKind { Ssh => "ssh" });

/// What a session on this server does by default: run the agent there, or
/// attach the server's tools to an agent running here.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultMode {
    Run,
    Attach,
}
wire_names!(DefaultMode { Run => "run", Attach => "attach" });

/// How freely agents may act on the server.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    ReadOnly,
    Ask,
    Full,
}
wire_names!(Policy { ReadOnly => "read_only", Ask => "ask", Full => "full" });

/// A `remote_connections` row.
#[derive(Debug, Clone, Serialize)]
pub struct RemoteConnection {
    pub id: String,
    pub user_id: Option<String>,
    pub name: String,
    pub kind: ConnKind,
    /// Set when the server was picked from `~/.ssh/config`: ssh is invoked
    /// with the alias so the config applies. Exactly one of this and `host`.
    pub ssh_alias: Option<String>,
    pub host: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// Folder on the server offered first.
    pub default_path: Option<String>,
    pub default_mode: DefaultMode,
    pub policy: Policy,
    pub forward_api_keys: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Create body: a connection without its id, owner and timestamps.
#[derive(Debug, Clone, Deserialize)]
pub struct ConnectionInput {
    pub name: String,
    #[serde(default)]
    pub ssh_alias: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub default_path: Option<String>,
    #[serde(default = "default_mode")]
    pub default_mode: DefaultMode,
    #[serde(default = "default_policy")]
    pub policy: Policy,
    #[serde(default)]
    pub forward_api_keys: bool,
}

fn default_mode() -> DefaultMode {
    DefaultMode::Run
}
fn default_policy() -> Policy {
    Policy::Ask
}

/// PATCH body. An absent field stays as it is; for the nullable fields,
/// `null` clears the value (absent → `None`, `null` → `Some(None)`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConnectionPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub ssh_alias: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub host: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub user: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub port: Option<Option<u16>>,
    #[serde(default, deserialize_with = "nullable")]
    pub identity_file: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub default_path: Option<Option<String>>,
    #[serde(default)]
    pub default_mode: Option<DefaultMode>,
    #[serde(default)]
    pub policy: Option<Policy>,
    #[serde(default)]
    pub forward_api_keys: Option<bool>,
}

/// A present field, `null` included, becomes `Some(..)`; `#[serde(default)]`
/// leaves an absent one `None`.
fn nullable<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

pub(crate) const NAME_MAX_CHARS: usize = 64;
/// What the user is told about a port that isn't one.
pub(crate) const BAD_PORT: &str = "Ports run from 1 to 65535.";
const HOST_MAX_LEN: usize = 253;
const USER_MAX_LEN: usize = 64;
const IDENTITY_MAX_LEN: usize = 512;

fn valid_host(h: &str) -> bool {
    h.len() <= HOST_MAX_LEN && host_re().is_match(h)
}
fn valid_alias(a: &str) -> bool {
    a.len() <= HOST_MAX_LEN && alias_re().is_match(a)
}

impl ConnectionInput {
    /// Checks every field; the error is the message the user sees.
    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Give the server a name.".into());
        }
        if name.chars().count() > NAME_MAX_CHARS {
            return Err("Keep the name to 64 characters or fewer.".into());
        }
        let valid = match (self.ssh_alias.as_deref(), self.host.as_deref()) {
            (Some(alias), None) => valid_alias(alias),
            (None, Some(host)) => valid_host(host),
            _ => return Err("Pick a host from your SSH config or enter a host name.".into()),
        };
        if !valid {
            return Err("That host name isn't valid.".into());
        }
        if let Some(user) = self.user.as_deref() {
            if user.is_empty() || user.len() > USER_MAX_LEN || !user_re().is_match(user) {
                return Err("That user name isn't valid.".into());
            }
        }
        if let Some(idf) = self.identity_file.as_deref() {
            if idf.is_empty() || idf.len() > IDENTITY_MAX_LEN || !ident_re().is_match(idf) {
                return Err("That key file path isn't valid.".into());
            }
        }
        if self.port == Some(0) {
            return Err(BAD_PORT.into());
        }
        if let Some(path) = self.default_path.as_deref() {
            if !is_absolute_remote_path(path) {
                return Err("Use an absolute folder path on the server.".into());
            }
        }
        Ok(())
    }
}

impl ConnectionPatch {
    /// The connection as it would be after this patch, ready to validate.
    pub fn apply(&self, c: &RemoteConnection) -> ConnectionInput {
        fn pick<T: Clone>(patch: &Option<T>, current: &T) -> T {
            patch.clone().unwrap_or_else(|| current.clone())
        }
        ConnectionInput {
            name: pick(&self.name, &c.name),
            ssh_alias: pick(&self.ssh_alias, &c.ssh_alias),
            host: pick(&self.host, &c.host),
            user: pick(&self.user, &c.user),
            port: pick(&self.port, &c.port),
            identity_file: pick(&self.identity_file, &c.identity_file),
            default_path: pick(&self.default_path, &c.default_path),
            default_mode: pick(&self.default_mode, &c.default_mode),
            policy: pick(&self.policy, &c.policy),
            forward_api_keys: pick(&self.forward_api_keys, &c.forward_api_keys),
        }
    }
}

/// Absolute on the server: POSIX `/…`, or a Windows drive path `C:\…` /
/// `C:/…`. `~/…`, bare `C:` and UNC shares are not.
pub fn is_absolute_remote_path(p: &str) -> bool {
    if p.starts_with('/') {
        return true;
    }
    let b = p.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str) -> ConnectionInput {
        ConnectionInput {
            name: name.into(),
            ssh_alias: None,
            host: Some("10.0.0.5".into()),
            user: Some("ubuntu".into()),
            port: None,
            identity_file: None,
            default_path: None,
            default_mode: DefaultMode::Run,
            policy: Policy::Ask,
            forward_api_keys: false,
        }
    }

    #[test]
    fn input_needs_exactly_one_of_alias_or_host() {
        let mut i = input("staging");
        i.host = None;
        i.ssh_alias = None;
        assert_eq!(
            i.validate().unwrap_err(),
            "Pick a host from your SSH config or enter a host name."
        );
        i.host = Some("10.0.0.5".into());
        i.ssh_alias = Some("staging".into());
        assert!(i.validate().is_err());
        i.ssh_alias = None;
        assert!(i.validate().is_ok());
    }

    #[test]
    fn input_rejects_option_injection_and_relative_paths() {
        let mut i = input("x");
        i.host = Some("-oProxyCommand=evil".into());
        assert_eq!(i.validate().unwrap_err(), "That host name isn't valid.");
        let mut i = input("x");
        i.default_path = Some("srv/app".into());
        assert_eq!(
            i.validate().unwrap_err(),
            "Use an absolute folder path on the server."
        );
    }

    #[test]
    fn absolute_remote_paths_cover_posix_and_windows() {
        for ok in ["/srv/app", "C:\\srv\\app", "d:/work"] {
            assert!(is_absolute_remote_path(ok), "{ok}");
        }
        for bad in ["srv", "~/app", "C:", "\\\\share\\x"] {
            assert!(!is_absolute_remote_path(bad), "{bad}");
        }
    }

    #[test]
    fn input_checks_name_user_key_file_and_port() {
        let mut i = input("   ");
        assert_eq!(i.validate().unwrap_err(), "Give the server a name.");
        i.name = "x".repeat(65);
        assert_eq!(
            i.validate().unwrap_err(),
            "Keep the name to 64 characters or fewer."
        );
        i.name = format!("  {}  ", "x".repeat(64));
        assert!(i.validate().is_ok(), "the name is measured trimmed");

        let mut i = input("x");
        i.user = Some("root;rm".into());
        assert_eq!(i.validate().unwrap_err(), "That user name isn't valid.");
        let mut i = input("x");
        i.identity_file = Some("~/.ssh/id $(evil)".into());
        assert_eq!(i.validate().unwrap_err(), "That key file path isn't valid.");
        let mut i = input("x");
        i.port = Some(0);
        assert_eq!(i.validate().unwrap_err(), "Ports run from 1 to 65535.");
        let mut i = input("x");
        i.host = None;
        i.ssh_alias = Some("-F/tmp/x".into());
        assert_eq!(i.validate().unwrap_err(), "That host name isn't valid.");
    }

    #[test]
    fn user_names_may_not_start_with_a_dash() {
        // `-Jjump@host` is read by ssh as a ProxyJump option, not a user.
        for ok in ["ubuntu", "deploy-bot", "_svc"] {
            let mut i = input("x");
            i.user = Some(ok.into());
            assert!(i.validate().is_ok(), "{ok}");
        }
        let mut i = input("x");
        i.user = Some("-Jjump".into());
        assert_eq!(i.validate().unwrap_err(), "That user name isn't valid.");
    }

    #[test]
    fn aliases_from_ssh_config_may_use_underscores() {
        let alias = |a: &str| {
            let mut i = input("x");
            i.host = None;
            i.ssh_alias = Some(a.into());
            i.validate()
        };
        for ok in ["my_server", "prod.eu-1", "_internal", "box+1"] {
            assert!(alias(ok).is_ok(), "{ok}");
        }
        for bad in ["-oProxyCommand=x", "a b", "a;b", ""] {
            assert_eq!(
                alias(bad).unwrap_err(),
                "That host name isn't valid.",
                "{bad:?}"
            );
        }
        assert!(alias(&"a".repeat(254)).is_err(), "longer than 253");
        let mut i = input("x");
        i.host = Some("_internal".into());
        assert!(i.validate().is_err(), "a manual host keeps the host rule");
    }

    #[test]
    fn the_alias_rule_differs_from_the_host_rule_as_its_doc_says() {
        // Both take an underscore inside.
        assert!(host_re().is_match("my_server") && alias_re().is_match("my_server"));
        // Only an alias may start with `_` or hold `+`.
        for name in ["_internal", "box+1"] {
            assert!(
                alias_re().is_match(name) && !host_re().is_match(name),
                "{name}"
            );
        }
        // Only a host may hold `:`.
        assert!(host_re().is_match("fe80::1") && !alias_re().is_match("fe80::1"));
    }

    #[test]
    fn input_defaults_mode_policy_and_key_forwarding() {
        let i: ConnectionInput =
            serde_json::from_str(r#"{"name":"staging","host":"10.0.0.5"}"#).unwrap();
        assert_eq!(i.default_mode, DefaultMode::Run);
        assert_eq!(i.policy, Policy::Ask);
        assert!(!i.forward_api_keys);
    }

    #[test]
    fn enums_use_snake_case_names() {
        assert_eq!(
            serde_json::to_string(&Policy::ReadOnly).unwrap(),
            r#""read_only""#
        );
        assert_eq!(
            serde_json::to_string(&DefaultMode::Attach).unwrap(),
            r#""attach""#
        );
        assert_eq!(serde_json::to_string(&ConnKind::Ssh).unwrap(), r#""ssh""#);
        for p in [Policy::ReadOnly, Policy::Ask, Policy::Full] {
            assert_eq!(p.as_str().parse::<Policy>().unwrap(), p);
        }
        for m in [DefaultMode::Run, DefaultMode::Attach] {
            assert_eq!(m.as_str().parse::<DefaultMode>().unwrap(), m);
        }
        assert_eq!("ssh".parse::<ConnKind>().unwrap(), ConnKind::Ssh);
        assert!("telnet".parse::<ConnKind>().is_err());
    }

    #[test]
    fn patch_tells_a_cleared_field_from_an_untouched_one() {
        let c = RemoteConnection {
            id: "c1".into(),
            user_id: None,
            name: "staging".into(),
            kind: ConnKind::Ssh,
            ssh_alias: None,
            host: Some("10.0.0.5".into()),
            user: Some("ubuntu".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/id_ed25519".into()),
            default_path: Some("/srv/app".into()),
            default_mode: DefaultMode::Attach,
            policy: Policy::Full,
            forward_api_keys: true,
            created_at: "t0".into(),
            updated_at: "t0".into(),
        };
        let p: ConnectionPatch =
            serde_json::from_str(r#"{"port":null,"policy":"read_only"}"#).unwrap();
        let i = p.apply(&c);
        assert_eq!(i.port, None, "null clears the port");
        assert_eq!(i.policy, Policy::ReadOnly);
        assert_eq!(i.identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(i.default_path.as_deref(), Some("/srv/app"));
        assert_eq!(i.host.as_deref(), Some("10.0.0.5"));
        assert_eq!(i.user.as_deref(), Some("ubuntu"));
        assert_eq!(i.name, "staging");
        assert_eq!(i.default_mode, DefaultMode::Attach);
        assert!(i.forward_api_keys);

        let p: ConnectionPatch =
            serde_json::from_str(r#"{"ssh_alias":"staging","host":null}"#).unwrap();
        let i = p.apply(&c);
        assert_eq!(i.ssh_alias.as_deref(), Some("staging"));
        assert_eq!(i.host, None);
        assert!(i.validate().is_ok());
    }
}
