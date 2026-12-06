//! The hosts in the user's `~/.ssh/config`, which the add-server dialog
//! offers to pick from. A picked host is saved by its alias, so ssh applies
//! the rest of the config itself. `Include` lines are followed as ssh
//! follows them; nothing here ever writes under `~/.ssh`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// How deep `Include`s nest before the deeper ones are left out.
const MAX_INCLUDE_DEPTH: usize = 8;
/// How many config files one read takes in at most, the main one included.
const MAX_FILES: usize = 256;
/// A config file larger than this is left out.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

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

/// The hosts in `<home>/.ssh/config` and the files it includes; none when
/// it is missing or unreadable.
pub async fn config_hosts(home: &Path) -> Vec<ConfigHost> {
    let home = home.to_path_buf();
    tokio::task::spawn_blocking(move || read_config_hosts(&home))
        .await
        .unwrap_or_default()
}

/// [`config_hosts`], reading the files as it goes.
fn read_config_hosts(home: &Path) -> Vec<ConfigHost> {
    let mut parser = Parser::default();
    let mut seen = HashSet::new();
    let main = home.join(".ssh").join("config");
    read_file(&mut parser, home, &main, 0, &mut seen);
    parser.hosts
}

/// Feeds the config file at `path` to `parser`, following its `Include`
/// lines `depth` levels down. A file already read (`seen`) isn't read
/// again, so a loop of includes ends.
fn read_file(
    parser: &mut Parser,
    home: &Path,
    path: &Path,
    depth: usize,
    seen: &mut HashSet<PathBuf>,
) {
    if depth > MAX_INCLUDE_DEPTH || seen.len() >= MAX_FILES {
        return;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return;
    }
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(real) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for (key, value) in config_lines(&text) {
        if key == "include" {
            // Its lines join the block the `Include` is in; once they are
            // read, that block is the current one again, as in ssh.
            let block = parser.current;
            for file in include_files(value, home) {
                read_file(parser, home, &file, depth + 1, seen);
            }
            parser.current = block;
        } else {
            parser.line(&key, value);
        }
    }
}

/// The files an `Include` line names, in order: each word is a path, a
/// glob (whose matches come sorted), `~/…` from the home, or relative to
/// `~/.ssh`. A word with a `%` token or an environment variable, which
/// Fleetify doesn't expand, is skipped.
fn include_files(value: &str, home: &Path) -> Vec<PathBuf> {
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: true,
    };
    let mut files = Vec::new();
    for word in words(value) {
        if word.contains('%') || word.contains('$') {
            continue;
        }
        let (base, rest) = if let Some(rest) = word.strip_prefix("~/") {
            (Some(home.to_path_buf()), rest)
        } else if word.starts_with('~') {
            // `~user/…`: another user's home.
            continue;
        } else if Path::new(&word).is_absolute() {
            (None, word.as_str())
        } else {
            (Some(home.join(".ssh")), word.as_str())
        };
        let pattern = match base {
            // The base is a path, not a pattern: its own `*`, `?` and `[`
            // match only themselves.
            Some(base) => {
                let Some(base) = base.to_str() else {
                    continue;
                };
                let sep = std::path::MAIN_SEPARATOR;
                format!("{}{sep}{rest}", glob::Pattern::escape(base))
            }
            None => rest.to_owned(),
        };
        let Ok(matches) = glob::glob_with(&pattern, options) else {
            continue;
        };
        files.extend(matches.flatten());
    }
    files
}

/// The words of an ssh config value: split on whitespace, a double-quoted
/// word kept whole without its quotes.
fn words(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in value.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words.retain(|w| !w.is_empty());
    words
}

/// The `key value` pairs of an ssh config, key lowercased, in order.
/// Blank lines and comments are left out.
fn config_lines(text: &str) -> impl Iterator<Item = (String, &str)> {
    text.lines().filter_map(|raw| {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        // `Key value` or `Key=value` (ssh_config allows either).
        let (key, value) = line.split_once(|c: char| c.is_whitespace() || c == '=')?;
        let value = value.trim_start();
        let value = value.strip_prefix('=').unwrap_or(value).trim();
        Some((key.to_lowercase(), value))
    })
}

/// The `Host` blocks of an ssh config, in order. Only `HostName`, `User`,
/// `Port` and `IdentityFile` are read. A block with only an alias is kept:
/// ssh applies the config. Wildcards, pattern lists and `Match` blocks are
/// left out. `Include` lines aren't followed: [`config_hosts`] follows them.
pub fn parse_ssh_config(text: &str) -> Vec<ConfigHost> {
    let mut parser = Parser::default();
    for (key, value) in config_lines(text) {
        parser.line(&key, value);
    }
    parser.hosts
}

/// The `Host` blocks read so far, and the one later settings go to.
#[derive(Default)]
struct Parser {
    hosts: Vec<ConfigHost>,
    /// The block in `hosts` that settings go to: none before the first
    /// `Host`, and in a wildcard or `Match` block, which are left out.
    current: Option<usize>,
}

impl Parser {
    /// One `key value` line, the key lowercased.
    fn line(&mut self, key: &str, value: &str) {
        if key == "match" {
            // A Match block ends the Host block before it. Not treated as
            // one, its settings (often `User root` for some pattern)
            // overwrote the preceding host's.
            self.current = None;
            return;
        }
        if key == "host" {
            self.current = None;
            // Skip wildcards / pattern lists.
            if value.is_empty()
                || value.chars().any(|c| c == '*' || c == '?')
                || value.contains(char::is_whitespace)
            {
                return;
            }
            self.hosts.push(ConfigHost {
                alias: value.to_string(),
                host: None,
                user: None,
                port: None,
                identity_file: None,
            });
            self.current = Some(self.hosts.len() - 1);
            return;
        }
        let Some(h) = self.current.and_then(|i| self.hosts.get_mut(i)) else {
            return;
        };
        match key {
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
