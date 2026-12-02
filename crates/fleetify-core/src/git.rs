//! Every git command Fleetify runs, and the checks on the branch names it
//! passes.
//!
//! A repository's config can name commands for git to run: `core.fsmonitor`
//! on every `status` and `diff`, hooks on commits, checkouts and fetches, an
//! external diff or a textconv on a patch, clean and smudge filters whenever
//! git reads or writes a file (and git-lfs's extensions inside its filter),
//! an ssh command, credential helper or upload-pack on a fetch. Whoever
//! writes a folder's `.git/config` picks those commands: an archive, a shared
//! folder, a tool at work in the project. Fleetify runs git in the folders it
//! shows without anyone asking it to, so its own git calls must not run them.
//! Every git call goes through [`tokio_command`] (or [`tokio_command_as`]),
//! which overrides them on the command line, where git gives them precedence
//! over every config file:
//!
//! - fixed settings for every call ([`FIXED`], and `core.hooksPath` pointed at
//!   a path that can't hold a hook), plus `--no-optional-locks`;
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
//! - A filter of the repository's own can't be replaced: it's emptied, and a
//!   call that writes objects or files then fails on it (`required`) rather
//!   than store or check out the bytes as they are, which for git-crypt is
//!   the plain text. A read (`status`, `diff`) goes on without it.
//! - A push to a repository on disk runs that repository's hooks, and git
//!   passes none of these settings to it: `receive-pack` gets them in
//!   `--receive-pack` instead.
//!
//! A program that runs git itself (`gh`) gets the same settings through its
//! environment ([`child_env`]).
//!
//! [`Profile::UserAction`] is for an action the user starts (Commit & push,
//! Create PR's commits and pushes, a push they ask for): the repository's
//! hooks, filters, signing and network settings apply, as with git in their
//! terminal.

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
    /// An action the user starts (a commit or push they ask for): the
    /// repository's hooks, filters, signing and network settings apply, as
    /// in a terminal. The fixed settings still apply.
    UserAction,
}

/// A config value given to one git call on its command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Override {
    /// The key, as `git config` prints it (bytes, on Unix).
    pub key: OsString,
    /// The value.
    pub value: OsString,
}

impl Override {
    fn new(key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }

    fn from_bytes(key: &[u8], value: &[u8]) -> Self {
        Self::new(os_from_bytes(key), os_from_bytes(value))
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

/// The settings every git call carries, a user's action included.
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
    // A submodule's changes as a line, not as a diff git makes inside the
    // submodule, with its config.
    ("diff.submodule", "short"),
    // `log` and `show` would run gpg.program on each signed commit.
    ("log.showSignature", "false"),
    // Run when a fetch reads a repository's alternates. Empty, git tries to
    // run "" and reports "cannot run :", which is harmless: a value such as
    // `true` would still start a process, and there's no `true` on Windows.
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

/// Subcommands that only read files of the working tree: an emptied filter
/// isn't `required` for them, so `status` and `diff` work (the file just
/// looks changed), where a write fails on it.
const READS_FILES: &[&str] = &["status", "diff", "ls-files", "log", "show", "blame", "grep"];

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
    invocation_with(profile, args, overrides, None)
}

/// [`invocation`], with `local_receive_pack` for a push to a repository on
/// disk ([`hardened_receive_pack`]).
fn invocation_with<S: AsRef<OsStr>>(
    profile: Profile,
    args: &[S],
    overrides: &[Override],
    local_receive_pack: Option<OsString>,
) -> Invocation {
    let sub = subcommand(args);
    let name = sub.map(|(_, name)| name).unwrap_or_default();
    let reads_files = READS_FILES.contains(&name);

    // The first `remote.<name>.uploadpack` (or `receivepack`) git reads wins,
    // and the command line is read last: these go in as the subcommand's own
    // option instead.
    let pack = |var: &[u8]| {
        overrides
            .iter()
            .find(|o| matches!(split_key(o.key.as_encoded_bytes()), (b"remote", Some(_), v) if v == var))
            .map(|o| o.value.clone())
    };
    let upload_pack = pack(b"uploadpack");
    let receive_pack = local_receive_pack.or_else(|| pack(b"receivepack"));

    let mut call = Invocation::default();
    call.args.push("--no-optional-locks".into());
    let mut settings: Vec<Override> = FIXED.iter().map(|&(k, v)| Override::new(k, v)).collect();
    if profile == Profile::Fleetify {
        settings.extend(fleetify_only());
    }
    for o in overrides {
        match split_key(o.key.as_encoded_bytes()) {
            (b"remote", Some(_), _) => {}
            (b"filter", Some(_), b"required") if reads_files => {
                settings.push(Override::new(o.key.clone(), "false"));
            }
            _ => settings.push(o.clone()),
        }
    }
    for (n, setting) in settings.iter().enumerate() {
        if setting.key.as_encoded_bytes().contains(&b'=') {
            let var = format!("FLEETIFY_GIT_CONFIG_{n}");
            let mut arg = OsString::from("--config-env=");
            arg.push(&setting.key);
            arg.push(format!("={var}"));
            call.args.push(arg);
            call.envs.push((var.into(), setting.value.clone()));
        } else {
            let mut kv = setting.key.clone();
            kv.push("=");
            kv.push(&setting.value);
            call.args.push("-c".into());
            call.args.push(kv);
        }
    }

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

/// The settings a call of Fleetify's own carries on top of [`FIXED`]: hooks
/// off, and no signed push (which runs gpg.program).
fn fleetify_only() -> [Override; 2] {
    [
        Override::new("core.hooksPath", hooks_off()),
        Override::new("push.gpgSign", "false"),
    ]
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

/// The `--receive-pack` for a push to a repository on disk: git runs it on
/// that repository, through the shell, with none of this call's settings.
/// It runs none of that repository's hooks, alternates command, fsmonitor
/// or maintenance (gc, which runs its recentObjectsHook), and doesn't update
/// a checked-out branch in its working tree (which would run its filters).
#[cfg(feature = "tokio")]
fn hardened_receive_pack() -> OsString {
    let mut hooks = OsString::from("core.hooksPath=");
    hooks.push(hooks_off());
    let mut command = OsString::from("git -c ");
    command.push(sq_quote(&hooks));
    command.push(
        " -c core.alternateRefsCommand= -c core.fsmonitor=false \
         -c receive.denyCurrentBranch=refuse -c receive.autogc=false receive-pack",
    );
    command
}

/// The repository a push sends to, from the arguments after `push`: the
/// first argument that isn't an option, else `--repo`.
#[cfg(feature = "tokio")]
fn push_target<S: AsRef<OsStr>>(args: &[S]) -> Option<String> {
    let mut args = args
        .iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned());
    let mut repo = None;
    while let Some(arg) = args.next() {
        if arg == "--end-of-options" {
            return args.next().or(repo);
        }
        if let Some(value) = arg.strip_prefix("--repo=") {
            repo = Some(value.to_string());
        } else if arg == "--repo" {
            repo = args.next();
        } else if matches!(
            arg.as_str(),
            "-o" | "--push-option" | "--receive-pack" | "--exec"
        ) {
            args.next();
        } else if !arg.starts_with('-') {
            return Some(arg);
        }
    }
    repo
}

/// Whether git reaches `url` through the local transport (a path or
/// `file://`), as git's `url_is_local_not_ssh` decides: no `:`, a `/` before
/// the first `:`, or a drive letter.
#[cfg(feature = "tokio")]
fn is_local_url(url: &str) -> bool {
    if url.starts_with("file://") {
        return true;
    }
    if url.contains("://") {
        return false;
    }
    let bytes = url.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    match url.find(':') {
        None => true,
        Some(_) if drive => true,
        Some(colon) => url[..colon].contains('/'),
    }
}

/// What git says when a write met a filter it may not run, or when a partial
/// clone couldn't fetch a file it lacks, explained for the user; `None` for
/// any other failure. `stderr` is git's.
pub fn explain_failure(stderr: &str) -> Option<&'static str> {
    if stderr.contains("filter") && stderr.contains("failed") {
        return Some(
            "This repository's own git config sets that filter (git-crypt, or git-lfs \
             at a path of its own, for example), and Fleetify doesn't run commands from \
             a repository's config on its own. Make this change from a terminal, or with \
             an action you start, such as Commit & push.",
        );
    }
    // A partial clone fetches a blob it lacks from its promisor remote.
    if stderr.contains("from promisor remote") {
        return Some(
            "This clone was made without some of its files, which git fetches when it \
             needs them, and git couldn't fetch this one. If Fleetify made the clone of a \
             private repository with an earlier version, update git to 2.36 or newer and \
             open the clone again, or remove it and add it again from its URL.",
        );
    }
    None
}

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
/// [`invocation`] lowers to `false` for a subcommand that only reads files.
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
fn split_key(key: &[u8]) -> (&[u8], Option<&[u8]>, &[u8]) {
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
fn non_utf8_repo_key(listing: &[u8]) -> Option<String> {
    parse_listing(listing)
        .into_iter()
        .find(|e| e.repo && std::str::from_utf8(&e.key).is_err())
        .map(|e| String::from_utf8_lossy(&e.key).into_owned())
}

/// `bytes` from git's output as an argument: the same bytes on Unix; git
/// writes UTF-8 on Windows.
fn os_from_bytes(bytes: &[u8]) -> OsString {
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
fn sq_quote(value: &OsStr) -> OsString {
    format!("'{}'", value.to_string_lossy().replace('\'', r"'\''")).into()
}

/// A git process for `args` in `dir`, with the fixed settings and nothing
/// read first: for the reads this module makes itself.
#[cfg(feature = "tokio")]
fn plain_command(program: &OsStr, dir: Option<&Path>, args: &[&str]) -> tokio::process::Command {
    let call = invocation(Profile::Fleetify, args, &[]);
    let mut command = crate::process::tokio_command(program);
    command.args(&call.args).envs(call.envs).kill_on_drop(true);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command
}

/// The lines git prints for `args` in `dir`, or `None` when it fails.
#[cfg(feature = "tokio")]
async fn lines(program: &OsStr, dir: Option<&Path>, args: &[&str]) -> Option<Vec<String>> {
    let run = plain_command(program, dir, args).output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .ok()?
        .ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .collect()
    })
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

/// For a push Fleetify makes on its own: [`hardened_receive_pack`] when the
/// repository it pushes to is on disk, `None` when it's remote. An error when
/// it pushes to both, as one `--receive-pack` would go to the remote one too.
#[cfg(feature = "tokio")]
async fn local_receive_pack<S: AsRef<OsStr>>(
    program: &OsStr,
    dir: Option<&Path>,
    after_push: &[S],
) -> std::io::Result<Option<OsString>> {
    let target = match push_target(after_push) {
        Some(target) => target,
        None => default_push_remote(program, dir).await,
    };
    let urls = match lines(
        program,
        dir,
        &["remote", "get-url", "--push", "--all", &target],
    )
    .await
    {
        Some(urls) if !urls.is_empty() => urls,
        // Not a remote's name: a URL or path.
        _ => vec![target],
    };
    let local = urls.iter().filter(|url| is_local_url(url)).count();
    if local == 0 {
        Ok(None)
    } else if local == urls.len() {
        Ok(Some(hardened_receive_pack()))
    } else {
        Err(std::io::Error::other(
            "this push goes to a repository on disk and to a remote one at once; \
             Fleetify pushes to one kind at a time",
        ))
    }
}

/// The remote a `git push` with none named goes to: the branch's push
/// remote, `remote.pushDefault`, the branch's remote, else `origin`.
#[cfg(feature = "tokio")]
async fn default_push_remote(program: &OsStr, dir: Option<&Path>) -> String {
    let head = lines(program, dir, &["symbolic-ref", "--short", "-q", "HEAD"]).await;
    let branch = head.and_then(|l| l.into_iter().next());
    let mut keys = Vec::new();
    if let Some(b) = &branch {
        keys.push(format!("branch.{b}.pushRemote"));
    }
    keys.push("remote.pushDefault".to_string());
    if let Some(b) = &branch {
        keys.push(format!("branch.{b}.remote"));
    }
    for key in keys {
        if let Some(name) = lines(program, dir, &["config", "--get", &key])
            .await
            .and_then(|l| l.into_iter().next())
        {
            return name;
        }
    }
    "origin".to_string()
}

/// A `git` command for `args` in `dir` (the current folder when `None`), as
/// Fleetify runs it on its own. See [the module docs](self). An error when
/// the repository's config can't be read, or a push goes to a repository on
/// disk and a remote one at once.
#[cfg(feature = "tokio")]
pub async fn tokio_command<S: AsRef<OsStr>>(
    dir: Option<&Path>,
    args: &[S],
) -> std::io::Result<tokio::process::Command> {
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
) -> std::io::Result<tokio::process::Command> {
    let program = program.as_ref();
    let overrides = if reads_config_first(profile, args) {
        repo_overrides(program, dir).await?
    } else {
        Vec::new()
    };
    let receive_pack = match subcommand(args) {
        Some((at, "push")) if profile == Profile::Fleetify => {
            local_receive_pack(program, dir, &args[at + 1..]).await?
        }
        _ => None,
    };
    let call = invocation_with(profile, args, &overrides, receive_pack);
    let mut command = crate::process::tokio_command(program);
    command.args(&call.args).envs(call.envs);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    Ok(command)
}

/// The environment for a program that runs git itself (`gh`) in `dir`: the
/// fixed settings and, for [`Profile::Fleetify`], hooks off and the
/// repository's overrides, as `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>` and
/// `GIT_CONFIG_VALUE_<n>`, numbered after the ones this process inherited.
/// `program` is the git that reads the config. An emptied filter stays
/// `required`: the program may run any git subcommand.
#[cfg(feature = "tokio")]
pub async fn child_env(
    program: impl AsRef<OsStr>,
    profile: Profile,
    dir: Option<&Path>,
) -> std::io::Result<Vec<(OsString, OsString)>> {
    let mut settings: Vec<Override> = FIXED.iter().map(|&(k, v)| Override::new(k, v)).collect();
    if profile == Profile::Fleetify {
        settings.extend(fleetify_only());
        let mut packs = false;
        for o in repo_overrides(program, dir).await? {
            match split_key(o.key.as_encoded_bytes()) {
                (b"remote", Some(_), _) => packs = true,
                _ => settings.push(o),
            }
        }
        // A repository's own upload-pack or receive-pack, and the hooks of a
        // repository on disk a push goes to, run over the file and ssh
        // transports only, and these settings reach neither: those
        // transports are off instead when the repository names a pack
        // program, and the file transport is off for every push.
        settings.push(Override::new("protocol.file.allow", "never"));
        if packs {
            settings.push(Override::new("protocol.ssh.allow", "never"));
        }
    }
    let inherited = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    let mut envs: Vec<(OsString, OsString)> = Vec::new();
    for (n, setting) in settings.iter().enumerate() {
        let n = inherited + n;
        envs.push((format!("GIT_CONFIG_KEY_{n}").into(), setting.key.clone()));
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
    Ok(envs)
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
    use super::trap::{isolate_process, isolated, TrapRepo, SSH_REMOTE};
    use super::*;

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// Plain git in `dir`, as the shell and the backend used to run it.
    fn plain(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
        isolated(dir).args(args).output().unwrap()
    }

    fn has(markers: &[String], name: &str) -> bool {
        markers.iter().any(|m| m == name)
    }

    /// Run `args` the way Fleetify does, in `repo`, with `stdin` if given.
    #[cfg(feature = "tokio")]
    async fn fleetify(
        profile: Profile,
        repo: &std::path::Path,
        args: &[&str],
        stdin: Option<&str>,
    ) -> std::process::Output {
        use tokio::io::AsyncWriteExt;
        let mut command = tokio_command_as("git", profile, Some(repo), args)
            .await
            .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut pipe = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            pipe.write_all(text.as_bytes()).await.unwrap();
        }
        drop(pipe);
        child.wait_with_output().await.unwrap()
    }

    /// The trap works: plain git runs what the repo's config names, so the
    /// tests below that find no marker mean something.
    #[test]
    fn plain_git_runs_the_commands_the_trap_repo_names() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());

        plain(&trap.repo, &["status", "--porcelain"]);
        let markers = trap.markers();
        for expected in ["fsmonitor", "filter-clean", "include-clean"] {
            assert!(
                has(&markers, expected),
                "status didn't run {expected}: {markers:?}"
            );
        }

        plain(&trap.repo, &["diff"]);
        plain(&trap.repo, &["log", "-p"]);
        plain(&trap.repo, &["fetch", "origin"]);
        plain(&trap.repo, &["fetch", SSH_REMOTE]);
        let mut fill = isolated(&trap.repo);
        fill.args(["credential", "fill"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut child = fill.spawn().unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"protocol=https\nhost=example.com\n\n")
            .unwrap();
        child.wait().unwrap();
        plain(&trap.repo, &["add", "-A"]);
        plain(&trap.repo, &["commit", "-q", "-m", "two"]);
        plain(
            &trap.repo,
            &["commit", "-q", "-S", "--allow-empty", "-m", "signed"],
        );
        plain(&trap.repo, &["push", "-q", "origin", "main"]);
        plain(&trap.repo, &["merge", "-q", "side"]);
        plain(&trap.repo, &["merge", "--abort"]);
        plain(&trap.repo, &["checkout", "-q", "feature"]);
        let markers = trap.markers();
        for expected in [
            "diff-external",
            "diff-command",
            "textconv",
            "filter-smudge",
            "upload-pack",
            "receive-pack",
            "ssh-command",
            "credential-helper",
            "gpg-program",
            "merge-driver",
            "hook-pre-commit",
            "hook-commit-msg",
            "hook-post-commit",
            "hook-post-checkout",
            "hook-pre-push",
            "hook-reference-transaction",
            "origin-pre-receive",
            "origin-update",
            "origin-post-receive",
            "origin-gc-hook",
        ] {
            assert!(
                has(&markers, expected),
                "plain git didn't run {expected}: {markers:?}"
            );
        }
    }

    /// What Fleetify reads, and its fetches, in a repo whose config names a
    /// command for each of them: none runs, and each call does its job.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn fleetify_reads_run_none_of_the_commands_a_repo_names() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        let reads: &[&[&str]] = &[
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
            &["remote", "get-url", "origin"],
            &["fetch", "origin"],
            &["fetch", "origin", "main"],
        ];
        for args in reads {
            let out = fleetify(Profile::Fleetify, &trap.repo, args, None).await;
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
        // These fail (no ssh server, no credential), and run nothing on the way.
        fleetify(Profile::Fleetify, &trap.repo, &["fetch", SSH_REMOTE], None).await;
        trap.assert_untouched("a fetch over ssh");
        let fill = "protocol=https\nhost=example.com\n\n";
        fleetify(
            Profile::Fleetify,
            &trap.repo,
            &["credential", "fill"],
            Some(fill),
        )
        .await;
        trap.assert_untouched("git credential fill");
    }

    /// A filter the repo defines can't run for Fleetify, and a write that
    /// needs it fails: git-crypt's text, a full-path git-lfs's object, never
    /// go in as the bytes on disk.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn a_write_that_needs_a_filter_of_the_repos_own_fails() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        assert_eq!(trap.staged("e.secret"), "bar\n", "the trap stores rot13");
        for args in [
            &["add", "-A"][..],
            &["commit", "-q", "-a", "-m", "snapshot"],
        ] {
            let out = fleetify(Profile::Fleetify, &trap.repo, args, None).await;
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "git {args:?} went through");
            assert!(explain_failure(&err).is_some(), "git {args:?}: {err}");
            trap.assert_untouched(&format!("git {args:?}"));
        }
        assert_eq!(trap.staged("e.secret"), "bar\n", "the plain text went in");
    }

    /// Every kind of write Fleetify makes, in a repo whose config names a
    /// command for each (but no filter, which would stop the write): none
    /// runs, the repository a push goes to included, and each does its job.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn fleetify_writes_run_none_of_the_commands_a_repo_names() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create_without_filters(dir.path());
        let worktree = dir.path().join("wt");
        let worktree = worktree.to_string_lossy();
        let calls: &[(&[&str], bool)] = &[
            (&["add", "-A"], true),
            (&["commit", "-q", "-m", "two"], true),
            (
                &["commit", "-q", "-S", "--allow-empty", "-m", "signed"],
                false,
            ),
            (&["push", "-q", "origin", "main"], true),
            (
                &[
                    "push",
                    "-q",
                    "--delete",
                    "--end-of-options",
                    "origin",
                    "gone",
                ],
                false,
            ),
            (&["merge", "-q", "side"], false),
            (&["merge", "--abort"], true),
            (&["checkout", "-q", "feature"], true),
            (&["checkout", "-q", "-b", "next", "main"], true),
            (&["merge", "--ff-only", "main"], true),
            (
                &["worktree", "add", "-q", "-b", "wt", &worktree, "main"],
                true,
            ),
            (&["branch", "-D", "feature"], true),
            (&["symbolic-ref", "HEAD", "refs/heads/main"], true),
            (&["pull", "--ff-only", "origin", "main"], true),
        ];
        for (args, succeeds) in calls {
            let out = fleetify(Profile::Fleetify, &trap.repo, args, None).await;
            if *succeeds {
                assert!(
                    out.status.success(),
                    "git {args:?} failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            trap.assert_untouched(&format!("git {args:?}"));
        }
    }

    /// An action the user starts runs the repo's hooks and filters, and the
    /// hooks of the repository it pushes to, as git in their terminal does;
    /// the fsmonitor still doesn't run.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn an_action_the_user_starts_runs_the_repos_hooks() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        for args in [
            &["add", "-A"][..],
            &["commit", "-q", "-m", "mine"],
            &["push", "-q", "origin", "main"],
        ] {
            let out = fleetify(Profile::UserAction, &trap.repo, args, None).await;
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let markers = trap.markers();
        for expected in [
            "hook-pre-commit",
            "filter-clean",
            "hook-pre-push",
            "origin-pre-receive",
        ] {
            assert!(has(&markers, expected), "no {expected}: {markers:?}");
        }
        assert!(!has(&markers, "fsmonitor"), "{markers:?}");
        assert_eq!(trap.staged("e.secret"), "gjb\n", "the repo's filter ran");
    }

    /// A process filter (git's long-running filter protocol) the repo names
    /// doesn't start. One that doesn't speak the protocol makes plain git
    /// fail outright, so it has a repo of its own here.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn a_process_filter_the_repo_names_doesnt_start() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| isolated(&repo).args(args).output().unwrap();
        let marker = dir.path().join("process");
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        std::fs::write(repo.join(".gitattributes"), "*.proc filter=proc\n").unwrap();
        std::fs::write(repo.join("d.proc"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        let touch = format!(
            "touch '{}'; false",
            marker.to_string_lossy().replace('\\', "/")
        );
        git(&["config", "filter.proc.process", &touch]);
        std::fs::write(repo.join("d.proc"), "two\n").unwrap();

        git(&["status", "--porcelain"]);
        assert!(marker.exists(), "plain git didn't start the process filter");
        std::fs::remove_file(&marker).unwrap();

        for args in [&["status", "--porcelain"][..], &["diff", "--stat"]] {
            let out = fleetify(Profile::Fleetify, &repo, args, None).await;
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                !marker.exists(),
                "git {args:?} started the repo's process filter"
            );
        }
    }

    /// A config git can't read stops the call instead of running it with
    /// none of the repository's values replaced.
    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn a_config_that_cant_be_read_stops_the_call() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        let config = trap.repo.join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str("[broken\n");
        std::fs::write(&config, text).unwrap();
        assert!(tokio_command(Some(&trap.repo), &["status"]).await.is_err());
    }

    /// git-lfs runs the extensions and transfer agents the config names,
    /// from any scope, whenever its filter runs. With one in the repo's own
    /// config, the lfs filter doesn't run for Fleetify. The stand-in below
    /// does what git-lfs does with an extension.
    #[cfg(all(unix, feature = "tokio"))]
    #[tokio::test]
    async fn git_lfs_runs_no_extension_the_repo_names() {
        use std::os::unix::fs::PermissionsExt;
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let lfs = bin.join("git-lfs");
        std::fs::write(
            &lfs,
            "#!/bin/sh\nif [ \"$1\" = clean ]; then\n  ext=$(git config --get-regexp '^lfs\\.extension\\..*\\.clean' | head -n1 | cut -d' ' -f2-)\n  [ -n \"$ext\" ] && sh -c \"$ext\" </dev/null >/dev/null\nfi\ncat\n",
        )
        .unwrap();
        std::fs::set_permissions(&lfs, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );

        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = isolated(&repo)
                .env("PATH", &path)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let marker = dir.path().join("extension");
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
        git(&["config", "filter.lfs.smudge", "git-lfs smudge -- %f"]);
        git(&["config", "filter.lfs.required", "true"]);
        std::fs::write(repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
        std::fs::write(repo.join("big.bin"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        git(&[
            "config",
            "lfs.extension.trap.clean",
            &format!("touch '{}'", marker.display()),
        ]);
        git(&["config", "lfs.extension.trap.priority", "0"]);
        std::fs::write(repo.join("big.bin"), "two\n").unwrap();

        git(&["status", "--porcelain"]);
        assert!(marker.exists(), "the stand-in ran no extension");
        std::fs::remove_file(&marker).unwrap();

        for args in [&["status", "--porcelain"][..], &["add", "-A"]] {
            let mut command = tokio_command(Some(&repo), args).await.unwrap();
            command.env("PATH", &path);
            command.output().await.unwrap();
            assert!(
                !marker.exists(),
                "git {args:?} ran the repo's lfs extension"
            );
        }
    }

    /// The same with the real git-lfs, where it's installed (CI has it).
    #[cfg(all(unix, feature = "tokio"))]
    #[tokio::test]
    async fn the_real_git_lfs_runs_no_extension_the_repo_names() {
        use std::os::unix::fs::PermissionsExt;
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        if !isolated(dir.path())
            .args(["lfs", "version"])
            .output()
            .is_ok_and(|o| o.status.success())
        {
            eprintln!("git-lfs isn't installed: skipped");
            return;
        }
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = isolated(&repo).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let marker = dir.path().join("extension");
        let ext = dir.path().join("ext.sh");
        std::fs::write(
            &ext,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&ext, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["lfs", "install", "--local"]);
        std::fs::write(
            repo.join(".gitattributes"),
            "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        )
        .unwrap();
        std::fs::write(repo.join("big.bin"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        let ext = ext.display().to_string();
        git(&["config", "lfs.extension.trap.clean", &format!("{ext} %f")]);
        git(&["config", "lfs.extension.trap.smudge", &format!("{ext} %f")]);
        git(&["config", "lfs.extension.trap.priority", "0"]);
        std::fs::write(repo.join("big.bin"), "two\n").unwrap();

        git(&["status", "--porcelain"]);
        assert!(
            marker.exists(),
            "git-lfs ran no extension: the test is wrong"
        );
        std::fs::remove_file(&marker).unwrap();

        for args in [&["status", "--porcelain"][..], &["add", "-A"]] {
            tokio_command(Some(&repo), args)
                .await
                .unwrap()
                .output()
                .await
                .unwrap();
            assert!(
                !marker.exists(),
                "git {args:?} ran the repo's lfs extension"
            );
        }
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
            "diff.submodule=short",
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
        assert!(
            before
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == "push.gpgSign=false"),
            "a push would sign: {before:?}"
        );
        assert!(call
            .envs
            .iter()
            .any(|(k, v)| k == "GIT_NO_LAZY_FETCH" && v == "1"));
    }

    #[test]
    fn an_action_the_user_starts_keeps_the_repos_hooks() {
        let call = invocation(Profile::UserAction, &["commit", "-m", "x"], &[]);
        let args = strings(&call.args);
        assert!(!args.iter().any(|a| a.starts_with("core.hooksPath")));
        assert!(args.iter().any(|a| a == "core.fsmonitor=false"));
        assert_eq!(&args[args.len() - 3..], ["commit", "-m", "x"]);
        assert!(!reads_config_first(Profile::UserAction, &["push"]));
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
        let overrides = [Override::new("filter.a=b.clean", "")];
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
            .map(|o| {
                (
                    o.key.to_string_lossy().into_owned(),
                    o.value.to_string_lossy().into_owned(),
                )
            })
            .collect()
    }

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn a_filter_the_repo_defines_is_emptied_and_made_required() {
        let out = overrides_from_listing(
            &listing(&[
                ("global", "filter.x.smudge", Some("user-smudge")),
                ("local", "filter.x.clean", Some("evil")),
                ("local", "filter.x.smudge", Some("evil")),
                ("local", "filter.x.required", Some("false")),
                ("global", "filter.y.clean", Some("user-only")),
                ("local", "filter.z.clean", Some("")),
            ]),
            None,
        );
        assert_eq!(
            pairs(&out),
            [
                pair("filter.x.clean", ""),
                pair("filter.x.smudge", "user-smudge"),
                pair("filter.x.required", "true"),
            ]
        );
    }

    /// A write fails on an emptied filter; a read (status, diff) goes on
    /// without it.
    #[test]
    fn an_emptied_filter_is_required_for_writes_only() {
        let overrides = [
            Override::new("filter.x.clean", ""),
            Override::new("filter.x.required", "true"),
        ];
        for (sub, required) in [
            ("status", "false"),
            ("diff", "false"),
            ("add", "true"),
            ("commit", "true"),
            ("checkout", "true"),
            ("worktree", "true"),
            ("pull", "true"),
            ("stash", "true"),
        ] {
            let call = invocation(Profile::Fleetify, &[sub], &overrides);
            let setting = format!("filter.x.required={required}");
            assert!(
                strings(&call.args).contains(&setting),
                "{sub}: {:?}",
                call.args
            );
        }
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

    /// git-lfs reads its extensions and transfer agents from every scope,
    /// so one in the repo's config turns every git-lfs filter off.
    #[test]
    fn an_lfs_command_in_the_repo_turns_git_lfs_off() {
        for key in [
            "lfs.extension.x.clean",
            "lfs.extension.x.smudge",
            "lfs.customtransfer.x.path",
            "lfs.standalonetransferagent",
        ] {
            let out = overrides_from_listing(
                &listing(&[
                    (
                        "system",
                        "filter.lfs.process",
                        Some("git-lfs filter-process"),
                    ),
                    ("system", "filter.lfs.required", Some("true")),
                    ("global", "filter.media.clean", Some("git-lfs clean -- %f")),
                    ("local", key, Some("evil")),
                ]),
                None,
            );
            let got = pairs(&out);
            for expected in [
                pair("filter.lfs.clean", ""),
                pair("filter.lfs.smudge", ""),
                pair("filter.lfs.process", ""),
                pair("filter.lfs.required", "true"),
                pair("filter.media.clean", ""),
                pair("filter.media.process", ""),
                pair("filter.media.required", "true"),
            ] {
                assert!(got.contains(&expected), "{key}: no {expected:?} in {got:?}");
            }
        }
        assert!(CONFIG_PATTERN.contains("lfs"));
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

    /// A key git prints in bytes that aren't UTF-8 is overridden as those
    /// bytes, not as a lossy copy git wouldn't match.
    #[cfg(unix)]
    #[test]
    fn a_driver_named_in_bytes_that_arent_utf8_is_still_overridden() {
        use std::os::unix::ffi::OsStrExt;
        let mut raw = b"local\0filter.\xff.clean\nevil\0".to_vec();
        raw.extend_from_slice(b"local\0core.sshcommand\nev\xffil\0");
        let out = overrides_from_listing(&raw, None);
        assert!(out
            .iter()
            .any(|o| o.key.as_bytes() == b"filter.\xff.clean" && o.value.is_empty()));
        let call = invocation(Profile::Fleetify, &["add"], &out);
        assert!(call
            .args
            .iter()
            .any(|a| a.as_bytes() == b"filter.\xff.clean="));
    }

    #[cfg(feature = "tokio")]
    #[test]
    fn a_push_target_is_read_from_the_arguments() {
        let target = |args: &[&str]| push_target(args);
        assert_eq!(target(&["origin", "main"]).as_deref(), Some("origin"));
        assert_eq!(target(&["-u", "origin", "HEAD"]).as_deref(), Some("origin"));
        assert_eq!(
            target(&["--delete", "--end-of-options", "origin", "x"]).as_deref(),
            Some("origin")
        );
        assert_eq!(target(&["-o", "ci.skip", "up"]).as_deref(), Some("up"));
        assert_eq!(
            target(&["--repo=/srv/r.git"]).as_deref(),
            Some("/srv/r.git")
        );
        assert_eq!(target(&["--repo", "up", "there"]).as_deref(), Some("there"));
        assert_eq!(target(&["--force-with-lease"]), None);
    }

    #[cfg(feature = "tokio")]
    #[test]
    fn local_urls_are_told_from_remote_ones() {
        for local in [
            "/srv/repo.git",
            "../origin.git",
            "file:///srv/repo.git",
            "C:/repos/x",
            "C:\\repos\\x",
            "./dir:with-colon",
            "origin.git",
        ] {
            assert!(is_local_url(local), "{local}");
        }
        for remote in [
            "https://github.com/a/b.git",
            "ssh://git@host/x",
            "git@github.com:a/b.git",
            "host:path",
            "[::1]:repo",
            "ext::sh -c x",
        ] {
            assert!(!is_local_url(remote), "{remote}");
        }
    }

    /// receive-pack on a repository on disk runs its maintenance (gc, with
    /// its recentObjectsHook) after a push unless told not to.
    #[cfg(feature = "tokio")]
    #[test]
    fn the_receive_pack_for_a_repository_on_disk_runs_no_maintenance() {
        let rp = hardened_receive_pack().to_string_lossy().into_owned();
        for setting in [
            "receive.autogc=false",
            "core.alternateRefsCommand=",
            "core.fsmonitor=false",
        ] {
            assert!(rp.contains(setting), "{rp}");
        }
        assert!(rp.ends_with(" receive-pack"), "{rp}");
    }

    /// Off Unix git's bytes go in as UTF-8: a key that isn't stops the call
    /// rather than become an override git wouldn't match.
    #[cfg(feature = "tokio")]
    #[test]
    fn a_key_that_isnt_utf8_is_found() {
        let raw = b"local\0filter.\xff.clean\nevil\0global\0credential.helper\nm\0".to_vec();
        assert_eq!(
            non_utf8_repo_key(&raw).as_deref(),
            Some("filter.\u{fffd}.clean")
        );
        let fine = b"local\0filter.x.clean\nevil\0global\0filter.\xff.clean\nmine\0".to_vec();
        assert_eq!(
            non_utf8_repo_key(&fine),
            None,
            "the user's own keys are theirs"
        );
    }

    #[test]
    fn a_failure_on_a_filter_is_explained() {
        assert!(explain_failure("fatal: a.txt: clean filter 'crypt' failed").is_some());
        assert!(explain_failure("error: e.secret: smudge filter crypt failed").is_some());
        assert!(explain_failure("fatal: not a git repository").is_none());
        assert!(
            explain_failure("fatal: could not fetch 1234abcd from promisor remote")
                .is_some_and(|why| why.contains("2.36"))
        );
    }

    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn a_program_that_runs_git_gets_the_overrides_through_its_environment() {
        isolate_process();
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        let envs = child_env("git", Profile::Fleetify, Some(&trap.repo))
            .await
            .unwrap();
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
        let out = isolated(&trap.repo)
            .args(["status", "--porcelain"])
            .envs(envs.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        trap.assert_untouched("git status with the child environment");
        let _ = out;

        // An action the user starts gets the fixed settings only.
        let envs = child_env("git", Profile::UserAction, Some(&trap.repo))
            .await
            .unwrap();
        assert!(!envs
            .iter()
            .any(|(_, v)| v == "core.hooksPath" || v == "filter.trap.clean"));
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
