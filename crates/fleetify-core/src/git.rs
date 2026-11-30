//! Every git command Fleetify runs, and the checks on the branch names it
//! passes.
//!
//! A repository's config can name commands for git to run: `core.fsmonitor`
//! on every `status` and `diff`, hooks on commits, checkouts and fetches, an
//! external diff or a textconv on a patch, clean and smudge filters whenever
//! git reads or writes a file, an ssh command, credential helper or
//! upload-pack on a fetch. Whoever writes a folder's `.git/config` picks those
//! commands: an archive, a shared folder, a tool at work in the project.
//! Fleetify runs git in the folders it shows without anyone asking it to, so
//! its own git calls must not run them. Every git call goes through
//! [`tokio_command`] (or [`tokio_command_as`]), which overrides them on the
//! command line, where git gives them precedence over every config file:
//!
//! - fixed settings for every call ([`FIXED`], and `core.hooksPath` pointed at
//!   a folder that can't exist), plus `--no-optional-locks`;
//! - `--no-ext-diff --no-textconv` on `diff`, `log` and `show`, and
//!   `--ignore-submodules=dirty` on `diff` and `status`, so git starts no
//!   `status` inside a submodule, whose config this module doesn't read;
//! - for the settings that hold a command but that people set for themselves
//!   too (an ssh command, credential helpers, filters such as git-lfs, gpg),
//!   a read of the config first ([`repo_overrides`]): a value set in the
//!   repository's own config (scope `local` or `worktree`) is replaced by the
//!   user's or the system's value, or by git's default when they set none. A
//!   repository's own upload-pack or receive-pack, which no later setting
//!   replaces, is replaced by the subcommand's `--upload-pack` or
//!   `--receive-pack`.
//!
//! A program that runs git itself (`gh`) gets the same settings through its
//! environment ([`child_env`]).
//!
//! The one exception is [`Profile::UserCommit`]: the commit the user asks for
//! runs the repository's hooks, filters and signing, as `git commit` in their
//! terminal does.

use std::ffi::{OsStr, OsString};
#[cfg(feature = "tokio")]
use std::path::Path;

#[cfg(any(test, feature = "test-support"))]
pub mod trap;

/// Whose git call this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// A call Fleetify makes on its own: everything a repository's config
    /// would run is off.
    Fleetify,
    /// The commit the user asks for (and the `git add` before it): the
    /// repository's hooks, filters and signing run, as in a terminal. The
    /// fixed settings still apply.
    UserCommit,
}

/// A config value given to one git call on its command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Override {
    /// The key, as `git config` prints it.
    pub key: String,
    /// The value.
    pub value: OsString,
}

impl Override {
    fn new(key: impl Into<String>, value: impl Into<OsString>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// The arguments and environment of one git call, from [`invocation`].
#[derive(Debug, Default)]
pub struct Invocation {
    /// The arguments after the program.
    pub args: Vec<OsString>,
    /// Environment variables to set.
    pub envs: Vec<(OsString, OsString)>,
}

/// The settings every git call carries, user commits included.
pub const FIXED: &[(&str, &str)] = &[
    // Run on every status and diff.
    ("core.fsmonitor", "false"),
    // A bare repository git finds by walking up from the folder (one kept in
    // a subfolder of a checkout) would bring a config of its own.
    ("safe.bareRepository", "explicit"),
    // The ext:: transport runs the command in the URL.
    ("protocol.ext.allow", "never"),
    // A backstop for a patch made without --no-ext-diff: git fails rather
    // than run a program.
    ("diff.external", ""),
    // `log` and `show` would run gpg.program on each signed commit.
    ("log.showSignature", "false"),
    // Run when a fetch reads a repository's alternates.
    ("core.alternateRefsCommand", ""),
    // A submodule has a config of its own, which repo_overrides doesn't read.
    ("submodule.recurse", "false"),
    ("fetch.recurseSubmodules", "false"),
    ("push.recurseSubmodules", "no"),
];

/// Subcommands that never need an object git would fetch on demand from a
/// promisor remote (a partial clone's), with whatever command the
/// repository's config names for that remote. They run with
/// `GIT_NO_LAZY_FETCH`.
const NO_LAZY_FETCH: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "rev-parse",
    "rev-list",
    "ls-files",
    "ls-tree",
    "cat-file",
    "for-each-ref",
    "show-ref",
    "symbolic-ref",
    "merge-base",
    "branch",
    "config",
    "remote",
    "describe",
    "check-ignore",
    "check-ref-format",
    "var",
];

/// Subcommands that run none of the settings [`repo_overrides`] replaces:
/// they read no file of the working tree, start no network transfer and make
/// no commit (and the ones in [`NO_LAZY_FETCH`] fetch nothing on demand).
/// Every other subcommand reads the config first.
const NO_CONFIG_READ: &[&str] = &[
    "rev-parse",
    "rev-list",
    "ls-tree",
    "cat-file",
    "for-each-ref",
    "show-ref",
    "symbolic-ref",
    "merge-base",
    "branch",
    "config",
    "describe",
    "check-ignore",
    "check-ref-format",
    "var",
    "log",
    "show",
    "init",
    "version",
];

/// The arguments and environment of a git call for `args` (the subcommand and
/// its arguments, optionally after `-c` settings of the caller's own), with
/// the settings of `profile` and `overrides` before the subcommand.
///
/// `--config-env` carries an override whose key holds `=` (a subsection can),
/// which `-c` would split at the wrong place.
pub fn invocation<S: AsRef<OsStr>>(
    profile: Profile,
    args: &[S],
    overrides: &[Override],
) -> Invocation {
    // The first `remote.<name>.uploadpack` (or `receivepack`) git reads wins,
    // and the command line is read last: these go in as the subcommand's own
    // option instead.
    let pack = |var: &str| {
        overrides
            .iter()
            .find(|o| matches!(split_key(&o.key), ("remote", Some(_), v) if v == var))
            .map(|o| o.value.clone())
    };
    let upload_pack = pack("uploadpack");
    let receive_pack = pack("receivepack");

    let mut call = Invocation::default();
    call.args.push("--no-optional-locks".into());
    let mut settings: Vec<Override> = FIXED.iter().map(|&(k, v)| Override::new(k, v)).collect();
    if profile == Profile::Fleetify {
        settings.push(Override::new("core.hooksPath", hooks_off()));
    }
    settings.extend(
        overrides
            .iter()
            .filter(|o| !matches!(split_key(&o.key), ("remote", Some(_), _)))
            .cloned(),
    );
    for (n, setting) in settings.iter().enumerate() {
        if setting.key.contains('=') {
            let var = format!("FLEETIFY_GIT_CONFIG_{n}");
            call.args
                .push(format!("--config-env={}={var}", setting.key).into());
            call.envs.push((var.into(), setting.value.clone()));
        } else {
            let mut kv = OsString::from(format!("{}=", setting.key));
            kv.push(&setting.value);
            call.args.push("-c".into());
            call.args.push(kv);
        }
    }

    let sub = subcommand(args);
    let name = sub.map(|(_, name)| name).unwrap_or_default();
    let fetches = matches!(name, "fetch" | "pull" | "ls-remote" | "clone");
    for (i, arg) in args.iter().enumerate() {
        call.args.push(arg.as_ref().to_owned());
        if Some(i) != sub.map(|(at, _)| at) {
            continue;
        }
        if matches!(name, "diff" | "log" | "show") {
            call.args.push("--no-ext-diff".into());
            call.args.push("--no-textconv".into());
        }
        if profile == Profile::Fleetify && matches!(name, "diff" | "status") {
            call.args.push("--ignore-submodules=dirty".into());
        }
        if let (true, Some(program)) = (fetches, &upload_pack) {
            let mut option = OsString::from("--upload-pack=");
            option.push(program);
            call.args.push(option);
        }
        if let ("push", Some(program)) = (name, &receive_pack) {
            let mut option = OsString::from("--receive-pack=");
            option.push(program);
            call.args.push(option);
        }
    }

    call.envs.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    // A partial clone fetches what it lacks on demand, with the remote's
    // upload-pack: none of that for a subcommand that only reads, nor for any
    // but a fetch when the repository names its own upload-pack.
    let no_lazy_fetch = NO_LAZY_FETCH.contains(&name) || (upload_pack.is_some() && !fetches);
    if profile == Profile::Fleetify && sub.is_some() && no_lazy_fetch {
        call.envs.push(("GIT_NO_LAZY_FETCH".into(), "1".into()));
    }
    call
}

/// Whether a call for `args` with `profile` reads the config first
/// ([`repo_overrides`]).
pub fn reads_config_first<S: AsRef<OsStr>>(profile: Profile, args: &[S]) -> bool {
    profile == Profile::Fleetify
        && subcommand(args).is_some_and(|(_, name)| !NO_CONFIG_READ.contains(&name))
}

/// The index and name of the subcommand in `args`: the first argument that
/// isn't an option, skipping the value of `-c` and `-C`.
fn subcommand<S: AsRef<OsStr>>(args: &[S]) -> Option<(usize, &str)> {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let arg = arg.as_ref();
        if arg == "-c" || arg == "-C" {
            i += 2;
        } else if arg.as_encoded_bytes().starts_with(b"-") {
            i += 1;
        } else {
            return Some((i, arg.to_str().unwrap_or_default()));
        }
    }
    None
}

/// A `core.hooksPath` no hook can be found under: a file, which can have
/// nothing below it. `/dev/null` on Unix. On Windows a path such as
/// `/dev/null` or `NUL` is relative to a drive or a folder another account
/// may be able to create, so it's the running program instead.
fn hooks_off() -> OsString {
    if cfg!(windows) {
        std::env::current_exe()
            .map(|exe| exe.into_os_string())
            .unwrap_or_else(|_| "NUL".into())
    } else {
        "/dev/null".into()
    }
}

/// The keys [`repo_overrides`] reads (`git config --get-regexp`): the
/// settings that hold a command, or (`filter.*.required`) that would make an
/// emptied filter fail.
pub const CONFIG_PATTERN: &str = r"^(filter\..+\.(clean|smudge|process|required)|core\.(sshcommand|askpass|gitproxy)|credential\.(.+\.)?helper|remote\..+\.(uploadpack|receivepack)|gpg\.(.+\.)?program|gpg\.ssh\.defaultkeycommand|merge\..+\.driver)$";

/// What git-lfs's `install` writes, which a repository's own config may hold
/// and which runs `git-lfs` from `PATH`, not a command of the repository's.
const LFS_FILTER: &[(&str, &str)] = &[
    ("clean", "git-lfs clean -- %f"),
    ("smudge", "git-lfs smudge -- %f"),
    ("smudge", "git-lfs smudge --skip -- %f"),
    ("process", "git-lfs filter-process"),
    ("process", "git-lfs filter-process --skip"),
];

/// One entry of `git config --show-scope -z --get-regexp`.
struct Entry {
    /// Set in the repository's own config (scope `local` or `worktree`).
    repo: bool,
    key: String,
    value: Option<OsString>,
}

/// The overrides for `listing`, the output of `git config --show-scope -z
/// --get-regexp` for [`CONFIG_PATTERN`] in the repository: each setting the
/// repository's own config makes gets the value the user's or the system's
/// config gives it, else git's default or a value that runs nothing.
///
/// `git_ssh` is `GIT_SSH`, which `core.sshCommand` takes precedence over: the
/// replacement for a repository's ssh command when the user set none.
pub fn overrides_from_listing(listing: &[u8], git_ssh: Option<&OsStr>) -> Vec<Override> {
    let entries = parse_listing(listing);
    let user_value = |key: &str| {
        entries
            .iter()
            .rev()
            .find(|e| !e.repo && e.key == key)
            .map(|e| e.value.clone().unwrap_or_default())
    };
    let mut out: Vec<Override> = Vec::new();

    let mut keys: Vec<&str> = Vec::new();
    for e in entries.iter().filter(|e| e.repo) {
        if !keys.contains(&e.key.as_str()) {
            keys.push(&e.key);
        }
    }
    for key in keys {
        let default = match split_key(key) {
            ("filter", Some(driver), var) => {
                if var == "required" || keeps_filter(&entries, driver) {
                    continue;
                }
                ""
            }
            ("core", None, "sshcommand") => {
                let value = user_value(key).unwrap_or_else(|| match git_ssh {
                    Some(program) => sq_quote(program),
                    None => "ssh".into(),
                });
                out.push(Override::new(key, value));
                continue;
            }
            ("core", None, "askpass") => "",
            ("core", None, "gitproxy") => {
                // The first matching entry wins and a later one can't unset
                // it, so the git:// transport it serves is off instead.
                out.push(Override::new("protocol.git.allow", "never"));
                continue;
            }
            ("credential", _, "helper") => continue,
            ("remote", Some(_), "uploadpack") => "git-upload-pack",
            ("remote", Some(_), "receivepack") => "git-receive-pack",
            ("gpg", None | Some("openpgp"), "program") => "gpg",
            ("gpg", Some("x509"), "program") => "gpgsm",
            ("gpg", Some("ssh"), "program") => "ssh-keygen",
            ("gpg", Some(_), "program")
            | ("gpg", Some("ssh"), "defaultkeycommand")
            | ("merge", Some(_), "driver") => "",
            _ => continue,
        };
        out.push(Override::new(
            key,
            user_value(key).unwrap_or_else(|| default.into()),
        ));
    }

    // A filter the repository defines a command for, emptied above, must not
    // make git fail for being required.
    for e in entries.iter().filter(|e| e.repo) {
        if let ("filter", Some(driver), "required") = split_key(&e.key) {
            let emptied = out
                .iter()
                .any(|o| matches!(split_key(&o.key), ("filter", Some(d), _) if d == driver));
            if emptied && !out.iter().any(|o| o.key == e.key) {
                let value = user_value(&e.key).unwrap_or_else(|| "false".into());
                out.push(Override::new(e.key.clone(), value));
            }
        }
    }

    // Credential helpers add up, and an empty value clears the list: clear
    // it, then give back the user's and the system's in their order.
    let is_helper = |e: &&Entry| matches!(split_key(&e.key), ("credential", _, "helper"));
    if entries.iter().filter(is_helper).any(|e| e.repo) {
        out.push(Override::new("credential.helper", ""));
        for e in entries.iter().filter(is_helper).filter(|e| !e.repo) {
            out.push(Override::new(
                e.key.clone(),
                e.value.clone().unwrap_or_default(),
            ));
        }
    }
    out
}

/// Whether filter `driver` is git-lfs as its `install` sets it up, in every
/// command the repository's config gives it.
fn keeps_filter(entries: &[Entry], driver: &str) -> bool {
    entries
        .iter()
        .filter(|e| e.repo)
        .all(|e| match split_key(&e.key) {
            ("filter", Some(d), var) if d == driver && var != "required" => {
                let value = e.value.as_deref().and_then(OsStr::to_str);
                LFS_FILTER
                    .iter()
                    .any(|&(v, cmd)| v == var && value == Some(cmd))
            }
            _ => true,
        })
}

/// `section.subsection.variable` split in three; the subsection may hold dots.
fn split_key(key: &str) -> (&str, Option<&str>, &str) {
    let (section, rest) = key.split_once('.').unwrap_or((key, ""));
    match rest.rsplit_once('.') {
        Some((subsection, var)) => (section, Some(subsection), var),
        None => (section, None, rest),
    }
}

fn parse_listing(listing: &[u8]) -> Vec<Entry> {
    let mut fields = listing.split(|&b| b == 0);
    let mut entries = Vec::new();
    while let (Some(scope), Some(item)) = (fields.next(), fields.next()) {
        let (key, value) = match item.iter().position(|&b| b == b'\n') {
            Some(nl) => {
                let value = String::from_utf8_lossy(&item[nl + 1..]).into_owned();
                (&item[..nl], Some(value.into()))
            }
            None => (item, None),
        };
        entries.push(Entry {
            repo: scope == b"local" || scope == b"worktree",
            key: String::from_utf8_lossy(key).into_owned(),
            value,
        });
    }
    entries
}

/// `value` in single quotes for `sh`, which runs `core.sshCommand`.
fn sq_quote(value: &OsStr) -> OsString {
    format!("'{}'", value.to_string_lossy().replace('\'', r"'\''")).into()
}

/// The overrides for the repository git finds from `dir` (the current folder
/// when `None`): [`overrides_from_listing`] on its config, read with
/// `program`. None when the config can't be read; git then fails on it in the
/// call itself as well.
#[cfg(feature = "tokio")]
pub async fn repo_overrides(program: impl AsRef<OsStr>, dir: Option<&Path>) -> Vec<Override> {
    let read = [
        "config",
        "--show-scope",
        "-z",
        "--get-regexp",
        CONFIG_PATTERN,
    ];
    let call = invocation(Profile::Fleetify, &read, &[]);
    let mut command = crate::process::tokio_command(program);
    command.args(&call.args).envs(call.envs);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), command.output()).await;
    match out {
        // `--get-regexp` exits 1 when nothing matches.
        Ok(Ok(out)) if out.status.success() => {
            let git_ssh = std::env::var_os("GIT_SSH");
            overrides_from_listing(&out.stdout, git_ssh.as_deref())
        }
        _ => Vec::new(),
    }
}

/// A `git` command for `args` in `dir` (the current folder when `None`), as
/// Fleetify runs it on its own. See [the module docs](self).
#[cfg(feature = "tokio")]
pub async fn tokio_command<S: AsRef<OsStr>>(
    dir: Option<&Path>,
    args: &[S],
) -> tokio::process::Command {
    tokio_command_as("git", Profile::Fleetify, dir, args).await
}

/// [`tokio_command`] for another git `program` (a resolved path) or for
/// `profile`.
#[cfg(feature = "tokio")]
pub async fn tokio_command_as<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    profile: Profile,
    dir: Option<&Path>,
    args: &[S],
) -> tokio::process::Command {
    let program = program.as_ref();
    let overrides = if reads_config_first(profile, args) {
        repo_overrides(program, dir).await
    } else {
        Vec::new()
    };
    let call = invocation(profile, args, &overrides);
    let mut command = crate::process::tokio_command(program);
    command.args(&call.args).envs(call.envs);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command
}

/// The environment for a program that runs git itself (`gh`) in `dir`: the
/// fixed settings, hooks off and the repository's overrides, as
/// `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>`,
/// numbered after the ones this process inherited. `program` is the git that
/// reads the config.
#[cfg(feature = "tokio")]
pub async fn child_env(
    program: impl AsRef<OsStr>,
    dir: Option<&Path>,
) -> Vec<(OsString, OsString)> {
    let mut settings: Vec<Override> = FIXED.iter().map(|&(k, v)| Override::new(k, v)).collect();
    settings.push(Override::new("core.hooksPath", hooks_off()));
    let mut packs = false;
    for o in repo_overrides(program, dir).await {
        match split_key(&o.key) {
            ("remote", Some(_), _) => packs = true,
            _ => settings.push(o),
        }
    }
    if packs {
        // A repository's own upload-pack or receive-pack runs over the file
        // and ssh transports only, and these settings can't replace it (the
        // first one git reads wins): those transports are off instead.
        settings.push(Override::new("protocol.file.allow", "never"));
        settings.push(Override::new("protocol.ssh.allow", "never"));
    }
    let inherited = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    let mut envs: Vec<(OsString, OsString)> = Vec::new();
    for (n, setting) in settings.iter().enumerate() {
        let n = inherited + n;
        envs.push((
            format!("GIT_CONFIG_KEY_{n}").into(),
            setting.key.clone().into(),
        ));
        envs.push((
            format!("GIT_CONFIG_VALUE_{n}").into(),
            setting.value.clone(),
        ));
    }
    envs.push((
        "GIT_CONFIG_COUNT".into(),
        (inherited + settings.len()).to_string().into(),
    ));
    envs.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    envs
}

/// Whether `name` is a branch name git accepts, as `git check-ref-format
/// --branch` checks it, and one no git command can take for an option: not
/// empty, no leading `-`, not `HEAD` or `@`, no `..`, `@{`, `//`, control
/// character, space, `~ ^ : ? * [ \`, no leading or trailing `/`, no trailing
/// `.`, and no component that starts with `.` or ends with `.lock`.
pub fn is_valid_branch_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('-')
        || name == "HEAD"
        || name == "@"
        || name.contains("..")
        || name.contains("@{")
        || name.ends_with('.')
    {
        return false;
    }
    if name
        .chars()
        .any(|c| c.is_ascii_control() || " ~^:?*[\\".contains(c))
    {
        return false;
    }
    name.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

#[cfg(test)]
mod tests {
    use super::trap::TrapRepo;
    use super::*;

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// Plain git in `dir`, as the shell and the backend used to run it.
    fn plain(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
        crate::process::command("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap()
    }

    /// The trap works: plain git runs what the repo's config names, so the
    /// test below that finds no marker means something.
    #[test]
    fn plain_git_runs_the_commands_the_trap_repo_names() {
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        plain(&trap.repo, &["status", "--porcelain"]);
        plain(&trap.repo, &["diff"]);
        plain(&trap.repo, &["log", "-p", "-1"]);
        plain(&trap.repo, &["fetch", "origin"]);
        plain(&trap.repo, &["add", "-A"]);
        plain(&trap.repo, &["commit", "-q", "-m", "two"]);
        plain(&trap.repo, &["push", "-q", "origin", "main"]);
        plain(&trap.repo, &["checkout", "-q", "feature"]);
        let markers = trap.markers();
        for expected in [
            "fsmonitor",
            "diff-external",
            "diff-command",
            "textconv",
            "filter-clean",
            "filter-smudge",
            "upload-pack",
            "receive-pack",
            "hook-pre-commit",
            "hook-commit-msg",
            "hook-post-commit",
            "hook-post-checkout",
            "hook-pre-push",
            "hook-reference-transaction",
        ] {
            assert!(
                markers.iter().any(|m| m == expected),
                "plain git didn't run {expected}: {markers:?}"
            );
        }
    }

    /// Every kind of call Fleetify makes, in a repo whose config names a
    /// command for each: none runs, and each call still does its job.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn fleetify_git_calls_run_none_of_the_commands_a_repo_names() {
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        let worktree = dir.path().join("wt");
        let worktree = worktree.to_string_lossy();
        let calls: &[&[&str]] = &[
            &["rev-parse", "--abbrev-ref", "HEAD"],
            &["status", "--porcelain"],
            &["status", "--porcelain", "-z", "--untracked-files=no"],
            &["diff"],
            &["diff", "HEAD", "--numstat"],
            &["diff", "--stat"],
            &["diff", "--name-only"],
            &["log", "-p", "-1"],
            &["log", "--oneline", "-8"],
            &["show", "HEAD"],
            &["ls-files", "-m"],
            &["fetch", "origin"],
            &["fetch", "origin", "main"],
            &["pull", "--ff-only", "origin", "main"],
            &["add", "-A"],
            &["commit", "-q", "-m", "two"],
            &["push", "-q", "origin", "main"],
            &["checkout", "-q", "feature"],
            &["checkout", "-q", "-b", "next", "main"],
            &["merge", "--ff-only", "main"],
            &["worktree", "add", "-q", "-b", "wt", &worktree, "main"],
            &["branch", "-D", "feature"],
            &["symbolic-ref", "HEAD", "refs/heads/main"],
        ];
        for args in calls {
            let out = tokio_command(Some(&trap.repo), args)
                .await
                .output()
                .await
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            if args == &["diff"] {
                let patch = String::from_utf8_lossy(&out.stdout);
                assert!(patch.contains("+two"), "no patch from git diff: {patch}");
            }
            trap.assert_untouched(&format!("git {args:?}"));
        }
    }

    /// The commit the user asks for runs the repo's hooks, as `git commit`
    /// in a terminal does; the fsmonitor still doesn't run.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn the_users_own_commit_runs_the_repos_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        for args in [&["add", "-A"][..], &["commit", "-q", "-m", "mine"]] {
            let out = tokio_command_as("git", Profile::UserCommit, Some(&trap.repo), args)
                .await
                .output()
                .await
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
        }
        let markers = trap.markers();
        assert!(
            markers.iter().any(|m| m == "hook-pre-commit"),
            "{markers:?}"
        );
        assert!(markers.iter().any(|m| m == "filter-clean"), "{markers:?}");
        assert!(!markers.iter().any(|m| m == "fsmonitor"), "{markers:?}");
    }

    #[test]
    fn the_overrides_go_before_the_subcommand_and_diff_options_after_it() {
        let call = invocation(Profile::Fleetify, &["diff", "HEAD", "--numstat"], &[]);
        let args = strings(&call.args);
        let sub = args.iter().position(|a| a == "diff").unwrap();
        assert_eq!(args[0], "--no-optional-locks");
        assert_eq!(
            &args[sub..],
            [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=dirty",
                "HEAD",
                "--numstat"
            ]
        );
        let before = &args[..sub];
        for setting in [
            "core.fsmonitor=false",
            "safe.bareRepository=explicit",
            "protocol.ext.allow=never",
            "diff.external=",
            "log.showSignature=false",
        ] {
            assert!(
                before.windows(2).any(|w| w[0] == "-c" && w[1] == setting),
                "no -c {setting} in {before:?}"
            );
        }
        assert!(
            before
                .windows(2)
                .any(|w| w[0] == "-c" && w[1].starts_with("core.hooksPath=")),
            "hooks stay on: {before:?}"
        );
        assert!(call
            .envs
            .iter()
            .any(|(k, v)| k == "GIT_NO_LAZY_FETCH" && v == "1"));
    }

    #[test]
    fn the_users_commit_keeps_the_repos_hooks() {
        let call = invocation(Profile::UserCommit, &["commit", "-m", "x"], &[]);
        let args = strings(&call.args);
        assert!(!args.iter().any(|a| a.starts_with("core.hooksPath")));
        assert!(args.iter().any(|a| a == "core.fsmonitor=false"));
        assert_eq!(&args[args.len() - 3..], ["commit", "-m", "x"]);
    }

    #[test]
    fn the_subcommand_is_found_after_global_options() {
        let call = invocation(
            Profile::Fleetify,
            &["-c", "credential.helper=", "log", "-1"],
            &[],
        );
        let args = strings(&call.args);
        let sub = args.iter().position(|a| a == "log").unwrap();
        assert_eq!(&args[sub - 2..sub], ["-c", "credential.helper="]);
        assert_eq!(&args[sub + 1..sub + 3], ["--no-ext-diff", "--no-textconv"]);
    }

    #[test]
    fn an_override_whose_key_holds_an_equals_sign_goes_through_the_environment() {
        let overrides = [Override {
            key: "filter.a=b.clean".into(),
            value: OsString::new(),
        }];
        let call = invocation(Profile::Fleetify, &["status"], &overrides);
        let args = strings(&call.args);
        let arg = args
            .iter()
            .find(|a| a.starts_with("--config-env=filter.a=b.clean="))
            .expect("no --config-env");
        let var = arg.rsplit('=').next().unwrap();
        assert!(call.envs.iter().any(|(k, v)| k == var && v.is_empty()));
        assert!(!args.iter().any(|a| a.starts_with("filter.a")));
    }

    /// `git config --show-scope -z --get-regexp` output for `entries`.
    fn listing(entries: &[(&str, &str, Option<&str>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (scope, key, value) in entries {
            out.extend_from_slice(scope.as_bytes());
            out.push(0);
            out.extend_from_slice(key.as_bytes());
            if let Some(v) = value {
                out.push(b'\n');
                out.extend_from_slice(v.as_bytes());
            }
            out.push(0);
        }
        out
    }

    fn pairs(overrides: &[Override]) -> Vec<(String, String)> {
        overrides
            .iter()
            .map(|o| (o.key.clone(), o.value.to_string_lossy().into_owned()))
            .collect()
    }

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn a_filter_the_repo_defines_is_emptied_and_the_users_own_kept() {
        let out = overrides_from_listing(
            &listing(&[
                ("global", "filter.x.smudge", Some("user-smudge")),
                ("local", "filter.x.clean", Some("evil")),
                ("local", "filter.x.smudge", Some("evil")),
                ("local", "filter.x.required", Some("true")),
                ("global", "filter.y.clean", Some("user-only")),
            ]),
            None,
        );
        assert_eq!(
            pairs(&out),
            [
                pair("filter.x.clean", ""),
                pair("filter.x.smudge", "user-smudge"),
                pair("filter.x.required", "false"),
            ]
        );
    }

    #[test]
    fn git_lfs_set_up_in_the_repo_keeps_working() {
        let out = overrides_from_listing(
            &listing(&[
                ("local", "filter.lfs.clean", Some("git-lfs clean -- %f")),
                ("local", "filter.lfs.smudge", Some("git-lfs smudge -- %f")),
                (
                    "local",
                    "filter.lfs.process",
                    Some("git-lfs filter-process"),
                ),
                ("local", "filter.lfs.required", Some("true")),
            ]),
            None,
        );
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn network_commands_the_repo_names_are_replaced() {
        let out = overrides_from_listing(
            &listing(&[
                ("local", "core.sshcommand", Some("evil")),
                ("local", "core.askpass", Some("evil")),
                ("local", "remote.origin.uploadpack", Some("evil")),
                ("worktree", "remote.origin.receivepack", Some("evil")),
                ("local", "core.gitproxy", Some("evil")),
                ("local", "gpg.program", Some("evil")),
                ("local", "gpg.ssh.program", Some("evil")),
                ("local", "merge.x.driver", Some("evil")),
                ("system", "core.askpass", Some("/usr/bin/ksshaskpass")),
            ]),
            None,
        );
        let got = pairs(&out);
        for expected in [
            pair("core.sshcommand", "ssh"),
            pair("core.askpass", "/usr/bin/ksshaskpass"),
            pair("remote.origin.uploadpack", "git-upload-pack"),
            pair("remote.origin.receivepack", "git-receive-pack"),
            pair("protocol.git.allow", "never"),
            pair("gpg.program", "gpg"),
            pair("gpg.ssh.program", "ssh-keygen"),
            pair("merge.x.driver", ""),
        ] {
            assert!(got.contains(&expected), "no {expected:?} in {got:?}");
        }
        assert!(!got.iter().any(|(_, v)| v == "evil"), "{got:?}");
    }

    #[test]
    fn the_users_ssh_program_replaces_the_repos_ssh_command() {
        let out = overrides_from_listing(
            &listing(&[("local", "core.sshcommand", Some("evil"))]),
            Some(OsStr::new("C:/Program Files/PuTTY/plink.exe")),
        );
        assert_eq!(
            pairs(&out),
            [pair(
                "core.sshcommand",
                "'C:/Program Files/PuTTY/plink.exe'"
            )]
        );
        let out = overrides_from_listing(
            &listing(&[
                ("global", "core.sshcommand", Some("ssh -i ~/.ssh/work")),
                ("local", "core.sshcommand", Some("evil")),
            ]),
            None,
        );
        assert_eq!(pairs(&out), [pair("core.sshcommand", "ssh -i ~/.ssh/work")]);
    }

    #[test]
    fn credential_helpers_from_the_repo_are_dropped_and_the_users_kept() {
        let out = overrides_from_listing(
            &listing(&[
                ("system", "credential.helper", Some("manager")),
                ("global", "credential.https://github.com.helper", Some("")),
                (
                    "global",
                    "credential.https://github.com.helper",
                    Some("!gh auth git-credential"),
                ),
                ("local", "credential.helper", Some("evil")),
            ]),
            None,
        );
        assert_eq!(
            pairs(&out),
            [
                pair("credential.helper", ""),
                pair("credential.helper", "manager"),
                pair("credential.https://github.com.helper", ""),
                pair(
                    "credential.https://github.com.helper",
                    "!gh auth git-credential"
                ),
            ]
        );
    }

    #[test]
    fn a_config_that_names_no_command_needs_no_override() {
        let out = overrides_from_listing(
            &listing(&[
                ("global", "credential.helper", Some("manager")),
                ("global", "core.sshcommand", Some("ssh -i k")),
                ("local", "filter.x.required", Some("true")),
                ("local", "core.bare", None),
            ]),
            None,
        );
        assert!(out.is_empty(), "{out:?}");
    }

    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn a_program_that_runs_git_gets_the_overrides_through_its_environment() {
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        let envs = child_env("git", Some(&trap.repo)).await;
        let get = |name: &str| {
            envs.iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.to_string_lossy().into_owned())
        };
        let count: usize = get("GIT_CONFIG_COUNT").unwrap().parse().unwrap();
        let entries: Vec<(String, String)> = (0..count)
            .filter_map(|i| {
                Some((
                    get(&format!("GIT_CONFIG_KEY_{i}"))?,
                    get(&format!("GIT_CONFIG_VALUE_{i}"))?,
                ))
            })
            .collect();
        assert!(entries.contains(&pair("core.fsmonitor", "false")));
        assert!(entries.contains(&pair("filter.trap.clean", "")));
        assert!(entries.iter().any(|(k, _)| k == "core.hooksPath"));

        // A git a program starts with that environment runs none of them.
        let out = crate::process::command("git")
            .args(["status", "--porcelain"])
            .current_dir(&trap.repo)
            .envs(envs.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        assert!(out.status.success());
        trap.assert_untouched("git status with the child environment");
    }

    #[test]
    fn branch_names_follow_git_check_ref_format_branch() {
        for good in [
            "main",
            "feat/x",
            "fleet/fix-a1b2c3d4-r2",
            "release-1.2",
            "origin/main",
            "a.b",
            "ünicode",
        ] {
            assert!(is_valid_branch_name(good), "{good}");
        }
        for bad in [
            "",
            "-x",
            "--upload-pack=touch x",
            "HEAD",
            "@",
            "a..b",
            "a b",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[b",
            "a\\b",
            "/a",
            "a/",
            "a//b",
            "a.",
            "a.lock",
            "a/b.lock/c",
            ".a",
            "a/.b",
            "a@{1}",
            "a\nb",
            "a\u{7f}b",
        ] {
            assert!(!is_valid_branch_name(bad), "{bad:?}");
        }
    }
}
