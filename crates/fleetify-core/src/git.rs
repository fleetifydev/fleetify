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

mod branch_name;
mod failure;
mod overrides;
#[cfg(feature = "tokio")]
mod push;

pub use branch_name::is_valid_branch_name;
pub use failure::explain_failure;
use overrides::{os_from_bytes, split_key};
pub use overrides::{overrides_from_listing, CONFIG_PATTERN};
#[cfg(feature = "tokio")]
pub use overrides::{own_filters, repo_overrides};
#[cfg(feature = "tokio")]
use push::local_receive_pack;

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

#[cfg(test)]
mod tests;
