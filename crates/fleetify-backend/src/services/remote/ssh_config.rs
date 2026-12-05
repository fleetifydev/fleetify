//! The hosts in the user's `~/.ssh/config`, which the add-server dialog
//! offers to pick from. A picked host is saved by its alias, so ssh applies
//! the rest of the config itself.

use std::path::Path;

use serde::Serialize;

/// A `Host` block: its alias and the settings the dialog shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConfigHost {
    pub alias: String,
    /// `HostName`, when the block sets one.
    pub host: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
}

/// The hosts in `<home>/.ssh/config`; none when it is missing or
/// unreadable.
pub async fn config_hosts(home: &Path) -> Vec<ConfigHost> {
    tokio::fs::read_to_string(home.join(".ssh").join("config"))
        .await
        .map(|text| parse_ssh_config(&text))
        .unwrap_or_default()
}

/// The `Host` blocks of an ssh config, in order. Only `HostName`, `User`,
/// `Port` and `IdentityFile` are read. A block with only an alias is kept:
/// ssh applies the config. Wildcards, pattern lists and `Match` blocks are
/// left out.
pub fn parse_ssh_config(text: &str) -> Vec<ConfigHost> {
    let mut hosts = Vec::new();
    let mut current: Option<ConfigHost> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // `Key value` or `Key=value` (ssh_config allows either).
        let Some((key, value)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        let key = key.to_lowercase();
        let value = value.trim_start();
        let value = value.strip_prefix('=').unwrap_or(value).trim();
        if key == "match" {
            // A Match block ends the Host block before it. Not treated as
            // one, its settings (often `User root` for some pattern)
            // overwrote the preceding host's.
            hosts.extend(current.take());
            continue;
        }
        if key == "host" {
            hosts.extend(current.take());
            // Skip wildcards / pattern lists.
            if value.is_empty()
                || value.chars().any(|c| c == '*' || c == '?')
                || value.contains(char::is_whitespace)
            {
                continue;
            }
            current = Some(ConfigHost {
                alias: value.to_string(),
                host: None,
                user: None,
                port: None,
                identity_file: None,
            });
            continue;
        }
        let Some(h) = current.as_mut() else { continue };
        match key.as_str() {
            "hostname" if !value.is_empty() => h.host = Some(value.to_string()),
            "user" if !value.is_empty() => h.user = Some(value.to_string()),
            "port" => {
                if let Ok(p) = value.parse::<u16>() {
                    h.port = Some(p);
                }
            }
            "identityfile" => {
                let v = value.trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    h.identity_file = Some(v.to_string());
                }
            }
            _ => {}
        }
    }
    hosts.extend(current);
    hosts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_only_block_is_kept() {
        // ssh applies the config, so an alias without a User or HostName is
        // a connection like any other.
        let parsed = parse_ssh_config("Host my-prod-box\n    Port 2222\nHost bare\n");
        assert_eq!(
            parsed,
            [
                ConfigHost {
                    alias: "my-prod-box".into(),
                    host: None,
                    user: None,
                    port: Some(2222),
                    identity_file: None,
                },
                ConfigHost {
                    alias: "bare".into(),
                    host: None,
                    user: None,
                    port: None,
                    identity_file: None,
                },
            ]
        );
    }

    #[test]
    fn parse_ssh_config_drops_wildcard_and_match_blocks() {
        let cfg = "\
            Host github.com gitlab.com\n    User git\n\
            Host *\n    User wildcard\n\
            Host actual\n    HostName real.example.com\n    User loseu\n\
        ";
        let parsed = parse_ssh_config(cfg);
        assert_eq!(parsed.len(), 1, "{parsed:?}");
        assert_eq!(parsed[0].alias, "actual");
        assert_eq!(parsed[0].host.as_deref(), Some("real.example.com"));
        assert_eq!(parsed[0].user.as_deref(), Some("loseu"));
        assert_eq!(parsed[0].port, None);
    }

    #[test]
    fn a_match_block_does_not_change_the_host_before_it() {
        let cfg = "\
            Host prod\n    HostName prod.example.com\n    User deploy\n    Port 2222\n\
            Match host *.internal\n    User root\n    Port 22\n\
            Host=eq\n  HostName = eq.example.com\n  User=me\n\
        ";
        let parsed = parse_ssh_config(cfg);
        assert_eq!(parsed.len(), 2, "{parsed:?}");
        assert_eq!(parsed[0].user.as_deref(), Some("deploy"));
        assert_eq!(parsed[0].port, Some(2222));
        assert_eq!(parsed[1].alias, "eq");
        assert_eq!(parsed[1].host.as_deref(), Some("eq.example.com"));
        assert_eq!(parsed[1].user.as_deref(), Some("me"));
    }

    #[test]
    fn parse_ssh_config_keeps_identity_file_and_strips_quotes() {
        let cfg = "\
            Host box\n    HostName 1.2.3.4\n    User u\n    IdentityFile \"~/.ssh/id_ed25519\"\n\
        ";
        let parsed = parse_ssh_config(cfg);
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].identity_file.as_deref(),
            Some("~/.ssh/id_ed25519")
        );
    }

    #[tokio::test]
    async fn config_hosts_reads_the_homes_ssh_config() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(config_hosts(home.path()).await, [], "no config, no hosts");
        std::fs::create_dir_all(home.path().join(".ssh")).unwrap();
        std::fs::write(home.path().join(".ssh/config"), "Host pi\n  User me\n").unwrap();
        let hosts = config_hosts(home.path()).await;
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].alias, "pi");
        assert_eq!(hosts[0].user.as_deref(), Some("me"));
    }
}
