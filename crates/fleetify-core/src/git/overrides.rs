//! The overrides for a repository's own config: [`repo_overrides`] reads the
//! settings that hold a command ([`CONFIG_PATTERN`]), and
//! [`overrides_from_listing`] gives each one the user's or the system's
//! value, git's default, or a value that runs nothing.

use std::ffi::{OsStr, OsString};
#[cfg(feature = "tokio")]
use std::path::Path;

#[cfg(feature = "tokio")]
use super::plain_command;
use super::Override;

/// The keys [`repo_overrides`] reads (`git config --get-regexp`): the
/// settings that hold a command, `filter.*.required`, and git-lfs's
/// extensions and transfer agents, which run inside its filter.
pub const CONFIG_PATTERN: &str = r"^(filter\..+\.(clean|smudge|process|required)|core\.(sshcommand|askpass|gitproxy)|credential\.(.+\.)?helper|remote\..+\.(uploadpack|receivepack)|gpg\.(.+\.)?program|gpg\.ssh\.defaultkeycommand|merge\..+\.driver|lfs\.extension\..+\.(clean|smudge)|lfs\.customtransfer\..+\.path|lfs\.standalonetransferagent)$";

/// What git-lfs's `install` writes, which a repository's own config may hold
/// and which runs `git-lfs` from `PATH`, not a command of the repository's.
const LFS_FILTER: &[(&[u8], &[u8])] = &[
    (b"clean", b"git-lfs clean -- %f"),
    (b"smudge", b"git-lfs smudge -- %f"),
    (b"smudge", b"git-lfs smudge --skip -- %f"),
    (b"process", b"git-lfs filter-process"),
    (b"process", b"git-lfs filter-process --skip"),
];

/// The filter commands a driver has.
const FILTER_COMMANDS: &[&[u8]] = &[b"clean", b"smudge", b"process"];

/// One entry of `git config --show-scope -z --get-regexp`.
struct Entry {
    /// Set in the repository's own config (scope `local` or `worktree`).
    repo: bool,
    key: Vec<u8>,
    value: Option<Vec<u8>>,
}

/// The overrides for `listing`, the output of `git config --show-scope -z
/// --get-regexp` for [`CONFIG_PATTERN`] in the repository: each setting the
/// repository's own config makes gets the value the user's or the system's
/// config gives it, else git's default or a value that runs nothing.
///
/// A filter command left empty makes its filter `required` (`true`), which
/// [`invocation`](super::invocation) lowers to `false` for a subcommand that only reads files.
/// With an extension or transfer agent of git-lfs in the repository's config,
/// every filter that runs git-lfs is emptied.
///
/// `git_ssh` is `GIT_SSH`, which `core.sshCommand` takes precedence over: the
/// replacement for a repository's ssh command when the user set none.
pub fn overrides_from_listing(listing: &[u8], git_ssh: Option<&OsStr>) -> Vec<Override> {
    let entries = parse_listing(listing);
    let user_value = |key: &[u8]| {
        entries
            .iter()
            .rev()
            .find(|e| !e.repo && e.key == key)
            .map(|e| e.value.clone().unwrap_or_default())
    };
    let mut out: Vec<Override> = Vec::new();
    // `filter.<driver>.` of each driver left with an empty command.
    let mut emptied: Vec<Vec<u8>> = Vec::new();

    let mut keys: Vec<&[u8]> = Vec::new();
    for e in entries.iter().filter(|e| e.repo) {
        if !keys.contains(&e.key.as_slice()) {
            keys.push(&e.key);
        }
    }
    for key in keys {
        let default: &[u8] = match split_key(key) {
            (b"filter", Some(driver), var) => {
                let names_a_command = entries.iter().any(|e| {
                    e.repo && e.key == key && e.value.as_ref().is_some_and(|v| !v.is_empty())
                });
                if var == b"required" || !names_a_command || keeps_filter(&entries, driver) {
                    continue;
                }
                let value = user_value(key).unwrap_or_default();
                if value.is_empty() {
                    push_unique(&mut emptied, filter_prefix(key));
                }
                out.push(Override::from_bytes(key, &value));
                continue;
            }
            (b"core", None, b"sshcommand") => {
                let value = match user_value(key) {
                    Some(value) => os_from_bytes(&value),
                    None => match git_ssh {
                        Some(program) => sq_quote(program),
                        None => "ssh".into(),
                    },
                };
                out.push(Override::new(os_from_bytes(key), value));
                continue;
            }
            (b"core", None, b"askpass") => b"",
            (b"core", None, b"gitproxy") => {
                // The first matching entry wins and a later one can't unset
                // it, so the git:// transport it serves is off instead.
                out.push(Override::new("protocol.git.allow", "never"));
                continue;
            }
            (b"remote", Some(_), b"uploadpack") => b"git-upload-pack",
            (b"remote", Some(_), b"receivepack") => b"git-receive-pack",
            (b"gpg", None | Some(b"openpgp"), b"program") => b"gpg",
            (b"gpg", Some(b"x509"), b"program") => b"gpgsm",
            (b"gpg", Some(b"ssh"), b"program") => b"ssh-keygen",
            (b"gpg", Some(_), b"program")
            | (b"gpg", Some(b"ssh"), b"defaultkeycommand")
            | (b"merge", Some(_), b"driver") => b"",
            // Credential helpers below; git-lfs's settings turn its filter
            // off below.
            _ => continue,
        };
        let value = user_value(key).unwrap_or_else(|| default.to_vec());
        out.push(Override::from_bytes(key, &value));
    }

    // git-lfs reads its extensions and custom transfer agents from every
    // scope, and runs them inside the lfs filter, whoever set that up.
    if entries.iter().any(|e| e.repo && is_lfs_command(&e.key)) {
        let mut drivers: Vec<Vec<u8>> = vec![b"filter.lfs.".to_vec()];
        for e in &entries {
            if let (b"filter", Some(_), var) = split_key(&e.key) {
                let runs_lfs = e.value.as_ref().is_some_and(|v| contains(v, b"git-lfs"));
                if FILTER_COMMANDS.contains(&var) && runs_lfs {
                    push_unique(&mut drivers, filter_prefix(&e.key));
                }
            }
        }
        for prefix in drivers {
            for var in FILTER_COMMANDS {
                out.push(Override::from_bytes(
                    &[prefix.as_slice(), var].concat(),
                    b"",
                ));
            }
            push_unique(&mut emptied, prefix);
        }
    }

    for prefix in &emptied {
        out.push(Override::from_bytes(
            &[prefix.as_slice(), b"required"].concat(),
            b"true",
        ));
    }

    // Credential helpers add up, and an empty value clears the list: clear
    // it, then give back the user's and the system's in their order.
    let is_helper = |e: &&Entry| matches!(split_key(&e.key), (b"credential", _, b"helper"));
    if entries.iter().filter(is_helper).any(|e| e.repo) {
        out.push(Override::new("credential.helper", ""));
        for e in entries.iter().filter(is_helper).filter(|e| !e.repo) {
            out.push(Override::from_bytes(
                &e.key,
                e.value.as_deref().unwrap_or_default(),
            ));
        }
    }
    out
}

/// A key of git-lfs's that names a command: an extension's clean or smudge,
/// a custom transfer agent's path, or the standalone agent to use.
fn is_lfs_command(key: &[u8]) -> bool {
    match split_key(key) {
        (b"lfs", Some(sub), b"clean" | b"smudge") => sub.starts_with(b"extension."),
        (b"lfs", Some(sub), b"path") => sub.starts_with(b"customtransfer."),
        (b"lfs", None, b"standalonetransferagent") => true,
        _ => false,
    }
}

/// Whether filter `driver` is git-lfs as its `install` sets it up, in every
/// command the repository's config gives it.
fn keeps_filter(entries: &[Entry], driver: &[u8]) -> bool {
    entries
        .iter()
        .filter(|e| e.repo)
        .all(|e| match split_key(&e.key) {
            (b"filter", Some(d), var) if d == driver && FILTER_COMMANDS.contains(&var) => {
                let value = e.value.as_deref();
                LFS_FILTER
                    .iter()
                    .any(|&(v, cmd)| v == var && value == Some(cmd))
            }
            _ => true,
        })
}

/// `filter.<driver>.` of a `filter.<driver>.<var>` key.
fn filter_prefix(key: &[u8]) -> Vec<u8> {
    let end = key
        .iter()
        .rposition(|&b| b == b'.')
        .map_or(key.len(), |i| i + 1);
    key[..end].to_vec()
}

fn push_unique(list: &mut Vec<Vec<u8>>, item: Vec<u8>) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// `section.subsection.variable` split in three; the subsection may hold dots.
pub(super) fn split_key(key: &[u8]) -> (&[u8], Option<&[u8]>, &[u8]) {
    let (section, rest) = match key.iter().position(|&b| b == b'.') {
        Some(dot) => (&key[..dot], &key[dot + 1..]),
        None => (key, &key[key.len()..]),
    };
    match rest.iter().rposition(|&b| b == b'.') {
        Some(dot) => (section, Some(&rest[..dot]), &rest[dot + 1..]),
        None => (section, None, rest),
    }
}

fn parse_listing(listing: &[u8]) -> Vec<Entry> {
    let mut fields = listing.split(|&b| b == 0);
    let mut entries = Vec::new();
    while let (Some(scope), Some(item)) = (fields.next(), fields.next()) {
        let (key, value) = match item.iter().position(|&b| b == b'\n') {
            Some(nl) => (&item[..nl], Some(item[nl + 1..].to_vec())),
            None => (item, None),
        };
        entries.push(Entry {
            repo: scope == b"local" || scope == b"worktree",
            key: key.to_vec(),
            value,
        });
    }
    entries
}

/// The first key the repository's own config sets in `listing` that isn't
/// UTF-8, shown with U+FFFD in place of the bytes that aren't.
#[cfg(feature = "tokio")]
pub(super) fn non_utf8_repo_key(listing: &[u8]) -> Option<String> {
    parse_listing(listing)
        .into_iter()
        .find(|e| e.repo && std::str::from_utf8(&e.key).is_err())
        .map(|e| String::from_utf8_lossy(&e.key).into_owned())
}

/// `bytes` from git's output as an argument: the same bytes on Unix; git
/// writes UTF-8 on Windows.
pub(super) fn os_from_bytes(bytes: &[u8]) -> OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(bytes.to_vec())
    }
    #[cfg(not(unix))]
    {
        String::from_utf8_lossy(bytes).into_owned().into()
    }
}

/// `value` in single quotes for `sh`, which runs `core.sshCommand` and the
/// local transport's receive-pack.
pub(super) fn sq_quote(value: &OsStr) -> OsString {
    format!("'{}'", value.to_string_lossy().replace('\'', r"'\''")).into()
}

/// The overrides for the repository git finds from `dir` (the current folder
/// when `None`): [`overrides_from_listing`] on its config, read with
/// `program`. An error when the config can't be read (or the read takes over
/// 10 s): the call doesn't run then, rather than run with the repository's
/// values in place.
#[cfg(feature = "tokio")]
pub async fn repo_overrides(
    program: impl AsRef<OsStr>,
    dir: Option<&Path>,
) -> std::io::Result<Vec<Override>> {
    let read = [
        "config",
        "--show-scope",
        "-z",
        "--get-regexp",
        CONFIG_PATTERN,
    ];
    let run = plain_command(program.as_ref(), dir, &read).output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "reading the repository's git config timed out",
            )
        })??;
    match out.status.code() {
        Some(0) => {
            // Off Unix an argument is Unicode: a key that isn't UTF-8 would
            // go back to git as another name, and the override miss.
            if !cfg!(unix) {
                if let Some(key) = non_utf8_repo_key(&out.stdout) {
                    return Err(std::io::Error::other(format!(
                        "this repository's git config sets {key}, a name that isn't UTF-8, \
                         which Fleetify can't override here"
                    )));
                }
            }
            let git_ssh = std::env::var_os("GIT_SSH");
            Ok(overrides_from_listing(&out.stdout, git_ssh.as_deref()))
        }
        // `--get-regexp` exits 1 when nothing matches.
        Some(1) => Ok(Vec::new()),
        // Anything else, a git before 2.26 (no `--show-scope`) included,
        // stops the call. Fleetify's builds run on git 2.34 and later (the
        // Linux build targets Ubuntu 22.04's glibc and git); macOS and
        // Windows ship newer ones.
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let hint = if err.contains("show-scope") {
                " (Fleetify needs git 2.26 or later)"
            } else {
                ""
            };
            Err(std::io::Error::other(format!(
                "couldn't read the repository's git config{hint}: {}",
                err.trim()
            )))
        }
    }
}

/// The filters of the repository's own that Fleetify's calls run without,
/// by driver name: a write of a file one applies to stops on it. For a
/// caller about to check files out on its own, which then refuses up front
/// rather than stop halfway.
#[cfg(feature = "tokio")]
pub async fn own_filters(dir: Option<&Path>) -> std::io::Result<Vec<String>> {
    let overrides = repo_overrides("git", dir).await?;
    Ok(overrides
        .iter()
        .filter_map(|o| match split_key(o.key.as_encoded_bytes()) {
            (b"filter", Some(driver), b"required") => {
                Some(String::from_utf8_lossy(driver).into_owned())
            }
            _ => None,
        })
        .collect())
}
