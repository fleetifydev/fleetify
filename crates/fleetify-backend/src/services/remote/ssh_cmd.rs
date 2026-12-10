//! The parts of every `ssh` command line Fleetify runs: the destination, the
//! options it always sets, the control socket (macOS/Linux) and the askpass
//! environment. Pure functions; the connection manager spawns ssh with them.
//!
//! Each saved server has a control socket of its own ([`control_path`]),
//! named after the server and its destination, not after the address ssh
//! reaches: two saved servers at one `user@host:port` (or two aliases whose
//! `ProxyCommand`s reach different machines) never share a master.

use std::path::{Path, PathBuf};

use super::askpass;
use super::model::RemoteConnection;

/// `ConnectTimeout`: seconds ssh waits for the server to answer.
pub const CONNECT_TIMEOUT_SECS: u32 = 15;

/// Longest control directory whose sockets still fit: macOS's `sun_path`
/// holds 104 bytes (103 and a NUL), less the `/`, the socket's 40-character
/// name ([`control_path`], as long as OpenSSH's `%C`) and the 17-char
/// temporary suffix ssh adds to the name while binding.
pub const MAX_CONTROL_DIR_LEN: usize = 45;

/// How many hex characters name a control socket.
const SOCKET_NAME_LEN: usize = 40;

const DEFAULT_PORT: u16 = 22;

/// Where ssh connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshDest {
    /// A `Host` from `~/.ssh/config`, passed as is so the config applies.
    Alias(String),
    /// A server entered by hand.
    Manual {
        host: String,
        user: Option<String>,
        port: Option<u16>,
        identity_file: Option<String>,
    },
}

impl SshDest {
    /// A saved connection's destination. Validation leaves exactly one of
    /// `ssh_alias` and `host` set; an alias ignores the manual fields.
    pub fn from_connection(c: &RemoteConnection) -> SshDest {
        match &c.ssh_alias {
            Some(alias) => SshDest::Alias(alias.clone()),
            None => SshDest::Manual {
                host: c.host.clone().unwrap_or_default(),
                user: c.user.clone(),
                port: c.port,
                identity_file: c.identity_file.clone(),
            },
        }
    }

    /// The arguments naming the destination: the alias, or `[-p port]
    /// [-i key] [user@]host`, leaving out port 22 and a missing user. A
    /// leading `~` in the key stands for `home`.
    pub fn args(&self, home: &Path) -> Vec<String> {
        match self {
            SshDest::Alias(alias) => vec![alias.clone()],
            SshDest::Manual {
                host,
                user,
                port,
                identity_file,
            } => {
                let mut args = Vec::new();
                if let Some(port) = port.filter(|&p| p != DEFAULT_PORT) {
                    args.push("-p".into());
                    args.push(port.to_string());
                }
                if let Some(key) = identity_file.as_deref().filter(|k| !k.is_empty()) {
                    args.push("-i".into());
                    args.push(expand_home(key, home));
                }
                args.push(user_at_host(user.as_deref(), host));
                args
            }
        }
    }

    /// How the destination is named to the user: the alias, or
    /// `[user@]host[:port]` (port 22 left out).
    pub fn label(&self) -> String {
        match self {
            SshDest::Alias(alias) => alias.clone(),
            SshDest::Manual {
                host, user, port, ..
            } => {
                let dest = user_at_host(user.as_deref(), host);
                match port.filter(|&p| p != DEFAULT_PORT) {
                    Some(port) => format!("{dest}:{port}"),
                    None => dest,
                }
            }
        }
    }
}

fn user_at_host(user: Option<&str>, host: &str) -> String {
    match user.filter(|u| !u.is_empty()) {
        Some(user) => format!("{user}@{host}"),
        None => host.to_string(),
    }
}

/// `~/…` and `~` become paths under `home`, so a pasted `~/.ssh/id_ed25519`
/// works without a shell. A `~` anywhere else is part of the path.
fn expand_home(path: &str, home: &Path) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest).to_string_lossy().into_owned()
    } else if path == "~" {
        home.to_string_lossy().into_owned()
    } else {
        path.to_string()
    }
}

/// Options every ssh call gets. Host key checking is left to the user's
/// config or OpenSSH's default (`ask`, which reaches the user through
/// askpass): Fleetify never sets `StrictHostKeyChecking`.
pub fn common_options() -> Vec<String> {
    options(false)
}

/// [`common_options`] for a check nobody waits on, on a connection without
/// a master (Windows): `BatchMode=yes`, so ssh asks nothing (no password,
/// passphrase or host key question) and fails at once instead of waiting
/// for an answer nobody gives. A key in ssh-agent still signs in.
pub fn batch_options() -> Vec<String> {
    options(true)
}

/// [`common_options`] for a command on a connection without a master
/// (Windows) that the user waits on, such as an agent's turn: it signs in
/// with a key only, so the one thing it may ask is that key's passphrase
/// (which the prompt broker keeps for the connection), never a password or
/// a keyboard-interactive question.
pub fn key_only_options() -> Vec<String> {
    let mut options = options(false);
    for option in [
        "PasswordAuthentication=no",
        "KbdInteractiveAuthentication=no",
    ] {
        options.push("-o".into());
        options.push(option.into());
    }
    options
}

fn options(batch: bool) -> Vec<String> {
    [
        format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"),
        // A dead connection is noticed within 45 s (three missed 15 s pings).
        "ServerAliveInterval=15".into(),
        "ServerAliveCountMax=3".into(),
        // Prompts go to the askpass program instead of failing the call.
        format!("BatchMode={}", if batch { "yes" } else { "no" }),
    ]
    .into_iter()
    .flat_map(|option| ["-o".to_string(), option])
    .collect()
}

/// Directory for the control sockets: `<fleetify_home>/ssh`, or
/// `/tmp/fleetify-<uid>` when that path is too long for a socket or holds a
/// character ssh reads as syntax in `ControlPath` (whitespace and quotes
/// split it, `%` and `$` expand). `/tmp` rather than `std::env::temp_dir()`,
/// which on macOS is a long `/var/folders/…` path. The caller creates the
/// directory with mode 0700.
pub fn control_dir(fleetify_home: &Path, uid: u32) -> PathBuf {
    let dir = fleetify_home.join("ssh");
    let fits = dir.as_os_str().len() <= MAX_CONTROL_DIR_LEN;
    let plain = !dir.to_string_lossy().chars().any(|c| {
        c.is_whitespace()
            || matches!(c, '"' | '\'' | '%' | '$')
            // `\` is Windows's separator; control sockets exist only on Unix.
            || (cfg!(unix) && c == '\\')
    });
    if fits && plain {
        dir
    } else {
        PathBuf::from(format!("/tmp/fleetify-{uid}"))
    }
}

/// The control socket in `dir` of saved server `id`, reached with
/// `dest_args` ([`SshDest::args`]): `<dir>/<40 lowercase hex characters>`,
/// the start of a SHA-256 of both. The same server at the same destination
/// always gets the same socket; another server, or a new destination, gets
/// another.
pub fn control_path(dir: &Path, id: &str, dest_args: &[String]) -> PathBuf {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut hash = Sha256::new();
    hash.update(id.as_bytes());
    // NUL can't occur in an argument, so the parts can't run together.
    for arg in dest_args {
        hash.update([0]);
        hash.update(arg.as_bytes());
    }
    let mut name = String::with_capacity(64);
    for byte in hash.finalize() {
        let _ = write!(name, "{byte:02x}");
    }
    name.truncate(SOCKET_NAME_LEN);
    dir.join(name)
}

/// Whether `name` could be a control socket [`control_path`] named.
pub fn is_control_socket_name(name: &str) -> bool {
    name.len() == SOCKET_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Options that route a call through the control socket `path`
/// ([`control_path`]). The master (`master`) owns the socket and exits with
/// its connection (`ControlPersist=no`); the others only use it.
pub fn control_options(path: &Path, master: bool) -> Vec<String> {
    let mut options = vec![
        "-o".to_string(),
        format!("ControlMaster={}", if master { "yes" } else { "no" }),
    ];
    if master {
        options.push("-o".into());
        options.push("ControlPersist=no".into());
    }
    options.push("-o".into());
    options.push(format!("ControlPath={}", path.display()));
    options
}

/// Options that keep a call off every master, one the user's
/// `~/.ssh/config` asks for (`ControlMaster auto`, `ControlPersist`)
/// included: it neither rides one nor leaves one behind. None on Windows,
/// whose ssh has no masters (each command signs in by itself there).
pub fn no_master_options() -> Vec<String> {
    if cfg!(unix) {
        ["-o", "ControlMaster=no", "-o", "ControlPath=none"]
            .map(String::from)
            .to_vec()
    } else {
        Vec::new()
    }
}

/// What an ssh child needs to send its prompts to Fleetify.
pub struct AskpassEnv {
    /// The program ssh runs to ask (the Fleetify binary in askpass mode).
    pub program: PathBuf,
    /// The backend endpoint the askpass program posts the prompt to.
    pub url: String,
    /// The one-shot token that ties a prompt to its connection.
    pub token: String,
}

/// Environment for every ssh child. `display_set`: whether `DISPLAY` is
/// already set in Fleetify's environment.
pub fn askpass_env(a: &AskpassEnv, display_set: bool) -> Vec<(String, String)> {
    let mut env = vec![
        (
            "SSH_ASKPASS".to_string(),
            a.program.to_string_lossy().into_owned(),
        ),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        (askpass::ENV_URL.into(), a.url.clone()),
        (askpass::ENV_TOKEN.into(), a.token.clone()),
    ];
    if !display_set {
        // OpenSSH before 8.4 has no SSH_ASKPASS_REQUIRE and runs askpass
        // only when DISPLAY is set.
        env.push(("DISPLAY".into(), ":0".into()));
    }
    env
}

/// POSIX-style single-quote shell quoter. Wraps `value` in `'…'` and
/// escapes embedded single quotes via the classic `'\''` trick.
pub fn sh_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".into();
    }
    let escaped = value.replace('\'', r"'\''");
    format!("'{escaped}'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::remote::model::{ConnKind, ConnectionPatch, DefaultMode, Policy};

    #[test]
    fn alias_destination_passes_only_the_alias() {
        assert_eq!(
            SshDest::Alias("staging".into()).args(Path::new("/home/me")),
            vec!["staging"]
        );
    }

    #[test]
    fn manual_destination_expands_the_key_and_omits_defaults() {
        let d = SshDest::Manual {
            host: "10.0.0.5".into(),
            user: Some("ubuntu".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/id_ed25519".into()),
        };
        // `Path::join` puts the platform's separator after the home.
        let key = if cfg!(windows) {
            r"/home/me\.ssh/id_ed25519"
        } else {
            "/home/me/.ssh/id_ed25519"
        };
        assert_eq!(
            d.args(Path::new("/home/me")),
            vec!["-p", "2222", "-i", key, "ubuntu@10.0.0.5"]
        );
        let d = SshDest::Manual {
            host: "h".into(),
            user: None,
            port: Some(22),
            identity_file: None,
        };
        assert_eq!(d.args(Path::new("/x")), vec!["h"]);
    }

    #[test]
    fn only_a_leading_tilde_in_the_key_stands_for_home() {
        let key_arg = |identity_file: &str| {
            let d = SshDest::Manual {
                host: "h".into(),
                user: None,
                port: None,
                identity_file: Some(identity_file.into()),
            };
            d.args(Path::new("/home/RUNNER~1"))[1].clone()
        };
        assert_eq!(key_arg("~"), "/home/RUNNER~1");
        assert_eq!(key_arg("keys/RUNNER~1/id"), "keys/RUNNER~1/id");
        assert_eq!(key_arg("/etc/ssh/key"), "/etc/ssh/key");
    }

    #[test]
    fn label_is_the_alias_or_user_at_host_with_a_non_default_port() {
        assert_eq!(SshDest::Alias("staging".into()).label(), "staging");
        let d = SshDest::Manual {
            host: "10.0.0.5".into(),
            user: Some("ubuntu".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/id".into()),
        };
        assert_eq!(d.label(), "ubuntu@10.0.0.5:2222");
        let d = SshDest::Manual {
            host: "h".into(),
            user: None,
            port: Some(22),
            identity_file: None,
        };
        assert_eq!(d.label(), "h");
    }

    fn conn(ssh_alias: Option<&str>, host: Option<&str>) -> RemoteConnection {
        RemoteConnection {
            id: "c1".into(),
            user_id: None,
            name: "staging".into(),
            kind: ConnKind::Ssh,
            ssh_alias: ssh_alias.map(Into::into),
            host: host.map(Into::into),
            user: Some("ubuntu".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/id".into()),
            default_path: None,
            default_mode: DefaultMode::Run,
            policy: Policy::Ask,
            forward_api_keys: false,
            created_at: "t0".into(),
            updated_at: "t0".into(),
        }
    }

    #[test]
    fn a_saved_alias_ignores_the_manual_fields() {
        assert_eq!(
            SshDest::from_connection(&conn(Some("staging"), None)),
            SshDest::Alias("staging".into())
        );
        assert_eq!(
            SshDest::from_connection(&conn(None, Some("10.0.0.5"))),
            SshDest::Manual {
                host: "10.0.0.5".into(),
                user: Some("ubuntu".into()),
                port: Some(2222),
                identity_file: Some("~/.ssh/id".into()),
            }
        );
    }

    #[test]
    fn a_valid_manual_destination_never_reads_as_an_ssh_option() {
        for user in ["ubuntu", "deploy-bot", "_svc", "-Jjump", "-oProxyCommand"] {
            let mut c = conn(None, Some("10.0.0.5"));
            c.user = Some(user.into());
            // The row as the API validates it; refused users never get here.
            if ConnectionPatch::default().apply(&c).validate().is_err() {
                continue;
            }
            let args = SshDest::from_connection(&c).args(Path::new("/home/me"));
            for a in &args {
                assert!(
                    !a.starts_with('-') || a == "-p" || a == "-i",
                    "{a:?} would be an option: {args:?}"
                );
            }
        }
    }

    #[test]
    fn common_options_never_touch_host_key_checking() {
        let o = common_options().join(" ");
        assert!(
            o.contains("ConnectTimeout=15")
                && o.contains("ServerAliveInterval=15")
                && o.contains("ServerAliveCountMax=3")
                && o.contains("BatchMode=no")
        );
        assert!(!o.contains("StrictHostKeyChecking"));
        let o = common_options();
        assert!(
            o.chunks(2).all(|pair| pair[0] == "-o"),
            "every option is its own -o: {o:?}"
        );
    }

    #[test]
    fn batch_options_ask_nothing_and_differ_in_that_alone() {
        let batch = batch_options();
        assert!(batch.contains(&"BatchMode=yes".to_string()), "{batch:?}");
        assert!(!batch.contains(&"BatchMode=no".to_string()), "{batch:?}");
        let common = common_options();
        let differ: Vec<_> = batch.iter().zip(&common).filter(|(b, c)| b != c).collect();
        assert_eq!(differ.len(), 1, "{batch:?} vs {common:?}");
    }

    // Control sockets are Unix-only; on Windows `join` adds a `\`.
    #[cfg(unix)]
    #[test]
    fn control_dir_falls_back_when_the_socket_path_would_be_too_long() {
        assert_eq!(
            control_dir(Path::new("/home/me/.fleetify"), 1000),
            PathBuf::from("/home/me/.fleetify/ssh")
        );
        let long =
            Path::new("/Users/someone-with-a-long-name/Library/Application Support/fleetify-wt-42");
        assert_eq!(control_dir(long, 501), PathBuf::from("/tmp/fleetify-501"));
        // `<home>/ssh` of exactly MAX_CONTROL_DIR_LEN bytes still fits.
        let fits = format!("/{}", "a".repeat(MAX_CONTROL_DIR_LEN - "/ssh".len() - 1));
        assert_eq!(
            control_dir(Path::new(&fits), 7),
            Path::new(&fits).join("ssh")
        );
        let over = format!("{fits}b");
        assert_eq!(
            control_dir(Path::new(&over), 7),
            PathBuf::from("/tmp/fleetify-7")
        );
    }

    // Control sockets are Unix-only.
    #[cfg(unix)]
    #[test]
    fn control_dir_falls_back_when_ssh_would_misread_the_path() {
        // ssh splits `ControlPath=` on spaces and expands `%` and `${…}`.
        for home in ["/home/a b/.fleetify", "/home/50%/.fleetify", "/h/${X}/.f"] {
            assert_eq!(
                control_dir(Path::new(home), 1000),
                PathBuf::from("/tmp/fleetify-1000"),
                "{home}"
            );
        }
    }

    #[test]
    fn control_options_mark_the_master() {
        let sock = Path::new("/tmp/fleetify-1/0123456789abcdef0123456789abcdef01234567");
        assert_eq!(
            control_options(sock, true),
            vec![
                "-o",
                "ControlMaster=yes",
                "-o",
                "ControlPersist=no",
                "-o",
                "ControlPath=/tmp/fleetify-1/0123456789abcdef0123456789abcdef01234567"
            ]
        );
        assert_eq!(
            control_options(sock, false),
            vec![
                "-o",
                "ControlMaster=no",
                "-o",
                "ControlPath=/tmp/fleetify-1/0123456789abcdef0123456789abcdef01234567"
            ]
        );
    }

    #[test]
    fn each_saved_server_and_destination_has_a_socket_of_its_own() {
        let dir = Path::new("/tmp/fleetify-1");
        let args = |host: &str| SshDest::Alias(host.into()).args(Path::new("/home/me"));
        let sock = control_path(dir, "c1", &args("staging"));
        assert_eq!(sock.parent(), Some(dir));
        let name = sock.file_name().unwrap().to_str().unwrap();
        assert!(is_control_socket_name(name), "{name}");
        // Stable, so every call for the server finds its master.
        assert_eq!(control_path(dir, "c1", &args("staging")), sock);
        // Another server at the same address, or a new destination: another.
        assert_ne!(control_path(dir, "c2", &args("staging")), sock);
        assert_ne!(control_path(dir, "c1", &args("prod")), sock);
        // The parts don't run together.
        assert_ne!(
            control_path(dir, "c1", &["a".into(), "b".into()]),
            control_path(dir, "c1", &["ab".into()])
        );
        // As long as `%C`: the longest control directory still fits.
        assert_eq!(name.len(), 40);
    }

    #[test]
    fn only_forty_lowercase_hex_characters_name_a_socket() {
        assert!(is_control_socket_name(&"0a".repeat(20)));
        assert!(!is_control_socket_name(&"0A".repeat(20)));
        assert!(!is_control_socket_name(&"0a".repeat(19)));
        assert!(!is_control_socket_name(&format!("{}g", "0".repeat(39))));
        assert!(!is_control_socket_name(&format!("{}.pid", "0".repeat(36))));
    }

    #[test]
    fn askpass_env_forces_askpass_and_sets_display_only_when_missing() {
        let a = AskpassEnv {
            program: "/app/fleetify".into(),
            url: "http://127.0.0.1:8765/api/internal/remote/askpass".into(),
            token: "t".into(),
        };
        let env = askpass_env(&a, false);
        assert!(env.contains(&("SSH_ASKPASS_REQUIRE".into(), "force".into())));
        assert!(env.contains(&("DISPLAY".into(), ":0".into())));
        assert!(!askpass_env(&a, true).iter().any(|(k, _)| k == "DISPLAY"));
    }

    #[test]
    fn askpass_env_tells_the_helper_where_to_ask() {
        let a = AskpassEnv {
            program: "/app/fleetify".into(),
            url: "http://127.0.0.1:8765/api/internal/remote/askpass".into(),
            token: "t".into(),
        };
        let env = askpass_env(&a, true);
        for (k, v) in [
            ("SSH_ASKPASS", "/app/fleetify"),
            (
                "FLEETIFY_ASKPASS_URL",
                "http://127.0.0.1:8765/api/internal/remote/askpass",
            ),
            ("FLEETIFY_ASKPASS_TOKEN", "t"),
        ] {
            assert!(env.contains(&(k.into(), v.into())), "{k} in {env:?}");
        }
    }

    #[test]
    fn sh_quote_wraps_value_and_escapes_embedded_single_quote() {
        assert_eq!(sh_quote("hello"), "'hello'");
        assert_eq!(sh_quote(""), "''");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }
}
