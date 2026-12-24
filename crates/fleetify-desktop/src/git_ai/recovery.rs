//! The recovery policy, with no model in it: the commands the app runs for a
//! suggested recovery, vetted against the forms it knows, and how risky each is.

use super::*;

/// How much a recovery can change, as the approval dialog shows it. The app
/// rates it ([`recovery_risk`]); the model's own rating can only raise it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecoveryRisk {
    Low,
    Medium,
    High,
}

impl RecoveryRisk {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// What a value in a recovery command may be.
#[derive(Debug, Clone, Copy)]
enum Arg {
    /// A remote the repository has configured with a URL
    /// ([`RecoveryContext::remotes`]).
    Remote,
    /// A branch or `HEAD` ([`is_ref_name`]).
    Ref,
    /// What `git push` pushes: a ref, or `<ref>:<ref>`. Never `+<ref>`
    /// (a force) nor `:<ref>` (a deletion).
    PushRef,
    /// A host name, for `gh --hostname`.
    Host,
    /// OAuth scopes from [`ALLOWED_SCOPES`], comma-separated, for
    /// `gh auth refresh --scopes`.
    Scopes,
    /// `OWNER/REPO`.
    Repo,
}

impl Arg {
    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Remote => is_remote_name(value),
            Self::Ref => is_ref_name(value),
            Self::PushRef => match value.split_once(':') {
                Some((src, dst)) => is_ref_name(src) && is_ref_name(dst),
                None => is_ref_name(value),
            },
            Self::Host => is_host_name(value),
            Self::Scopes => value
                .split(',')
                .all(|scope| ALLOWED_SCOPES.contains(&scope)),
            Self::Repo => value.split_once('/').is_some_and(|(owner, name)| {
                is_repo_part(owner) && is_repo_part(name) && !owner.starts_with('.')
            }),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Remote => "remote name",
            Self::Ref => "branch name",
            Self::PushRef => "branch to push",
            Self::Host => "host name",
            Self::Scopes => "list of scopes",
            Self::Repo => "OWNER/REPO",
        }
    }
}

/// One shape of recovery command the app runs: `bin sub…`, then any of
/// `flags`, each at most once, any of `options` with its value (`--name
/// value`, or `--name=value` for a long one), and up to `positional.len()`
/// values in that order, at least `min_positional`. With `needs_option`, one
/// of the options must be given. With `needs_lfs`, git-lfs must be on PATH.
/// A form that `pushes` is rated high when it pushes to a protected branch
/// ([`push_risk`]).
struct RecoveryForm {
    bin: &'static str,
    sub: &'static [&'static str],
    flags: &'static [&'static str],
    options: &'static [(&'static str, Arg)],
    positional: &'static [Arg],
    min_positional: usize,
    needs_option: bool,
    needs_lfs: bool,
    pushes: bool,
    default_remote: DefaultRemote,
    risk: RecoveryRisk,
}

/// The remote a form uses when it is given none: git picks it from the
/// repository's config ([`RecoveryContext::push_remote`],
/// [`RecoveryContext::fetch_remote`]), and it must be a configured remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DefaultRemote {
    /// The form takes no remote.
    None,
    /// A push's.
    Push,
    /// A fetch's or a pull's; `git fetch --all` fetches every listed one.
    Fetch,
}

impl RecoveryForm {
    const fn new(bin: &'static str, sub: &'static [&'static str], risk: RecoveryRisk) -> Self {
        Self {
            bin,
            sub,
            flags: &[],
            options: &[],
            positional: &[],
            min_positional: 0,
            needs_option: false,
            needs_lfs: false,
            pushes: false,
            default_remote: DefaultRemote::None,
            risk,
        }
    }
}

const HOST_OPTIONS: &[(&str, Arg)] = &[("--hostname", Arg::Host), ("-h", Arg::Host)];

/// The `custom-command` recoveries the app runs, and nothing else: each
/// subcommand with the flags, options and values it may take. Every other
/// option, those that change what git or gh runs or where among them, is
/// refused.
const RECOVERY_FORMS: &[RecoveryForm] = &[
    RecoveryForm {
        flags: &["--prune", "--all", "--tags"],
        positional: &[Arg::Remote, Arg::Ref],
        default_remote: DefaultRemote::Fetch,
        ..RecoveryForm::new("git", &["fetch"], RecoveryRisk::Low)
    },
    RecoveryForm {
        flags: &["--rebase", "--ff-only", "--no-rebase"],
        positional: &[Arg::Remote, Arg::Ref],
        default_remote: DefaultRemote::Fetch,
        ..RecoveryForm::new("git", &["pull"], RecoveryRisk::Medium)
    },
    RecoveryForm {
        flags: &["-u", "--set-upstream", "--force-with-lease"],
        positional: &[Arg::Remote, Arg::PushRef],
        pushes: true,
        default_remote: DefaultRemote::Push,
        ..RecoveryForm::new("git", &["push"], RecoveryRisk::Medium)
    },
    RecoveryForm {
        options: &[("--set-upstream-to", Arg::Ref), ("-u", Arg::Ref)],
        positional: &[Arg::Ref],
        needs_option: true,
        ..RecoveryForm::new("git", &["branch"], RecoveryRisk::Low)
    },
    RecoveryForm::new("git", &["rebase", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["merge", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["cherry-pick", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["revert", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["am", "--abort"], RecoveryRisk::Medium),
    RecoveryForm {
        needs_lfs: true,
        ..RecoveryForm::new("git", &["lfs", "install"], RecoveryRisk::Medium)
    },
    RecoveryForm {
        needs_lfs: true,
        ..RecoveryForm::new("git", &["lfs", "pull"], RecoveryRisk::Low)
    },
    RecoveryForm {
        needs_lfs: true,
        ..RecoveryForm::new("git", &["lfs", "fetch"], RecoveryRisk::Low)
    },
    RecoveryForm {
        options: HOST_OPTIONS,
        ..RecoveryForm::new("gh", &["auth", "status"], RecoveryRisk::Low)
    },
    RecoveryForm {
        options: &[
            ("--hostname", Arg::Host),
            ("-h", Arg::Host),
            ("--scopes", Arg::Scopes),
            ("-s", Arg::Scopes),
        ],
        ..RecoveryForm::new("gh", &["auth", "refresh"], RecoveryRisk::Medium)
    },
    // It changes how git authenticates, for every repository.
    RecoveryForm {
        options: HOST_OPTIONS,
        ..RecoveryForm::new("gh", &["auth", "setup-git"], RecoveryRisk::High)
    },
    RecoveryForm {
        positional: &[Arg::Repo],
        min_positional: 1,
        ..RecoveryForm::new("gh", &["repo", "set-default"], RecoveryRisk::Low)
    },
];

/// Flags and options that make a command riskier than its form: a force
/// push, and a request for more scopes.
const RISKIER_FLAGS: &[(&str, RecoveryRisk)] = &[
    ("--force-with-lease", RecoveryRisk::High),
    ("--scopes", RecoveryRisk::High),
    ("-s", RecoveryRisk::High),
];

/// The scopes `gh auth refresh --scopes` may ask for.
const ALLOWED_SCOPES: &[&str] = &["repo", "workflow", "read:org"];

/// Options and words refused wherever they appear, with a message of their
/// own: they set configuration, a folder, or a program for git or gh to
/// run. None is in [`RECOVERY_FORMS`] either.
const REFUSED_ARGS: &[&str] = &[
    "-c",
    "-C",
    "--config-env",
    "--exec-path",
    "--upload-pack",
    "--receive-pack",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "alias",
];

/// Longest `custom-command` the app considers.
const MAX_RECOVERY_COMMAND: usize = 300;

/// What the recovery checks know of the repository a recovery runs in.
#[derive(Debug, Default, Clone)]
pub struct RecoveryContext {
    /// The remotes configured in it with a URL ([`remotes_with_a_url`]).
    pub remotes: Vec<String>,
    /// The branches a push to which is rated high: the base branch, and the
    /// default branch of `origin`.
    pub protected_branches: Vec<String>,
    /// The branch checked out, if any.
    pub current_branch: Option<String>,
    /// Whether `git-lfs` is on PATH.
    pub lfs_installed: bool,
    /// `push.default`, when it is set.
    pub push_default: Option<String>,
    /// The branch the checked-out branch tracks (`branch.<name>.merge`,
    /// without `refs/heads/`), if any.
    pub upstream_branch: Option<String>,
    /// The remote a push without a remote argument goes to, resolved as git
    /// does; `None` when it can't be told.
    pub push_remote: Option<String>,
    /// The remote a fetch or pull without a remote argument uses, resolved
    /// as git does; `None` when it can't be told.
    pub fetch_remote: Option<String>,
    /// Every name `git remote` lists, with a URL or not: what
    /// `git fetch --all` fetches.
    pub listed_remotes: Vec<String>,
}

/// What the checks need to know of the repository in `folder`, whose base
/// branch is `base`.
pub async fn recovery_context(folder: &Path, base: &str) -> RecoveryContext {
    let timeout = Duration::from_secs(5);
    let (ok, out) = git_out(
        folder,
        &["config", "--get-regexp", r"^remote\..*\.url$"],
        timeout,
    )
    .await;
    let remotes = if ok {
        remotes_with_a_url(&out)
    } else {
        Vec::new()
    };
    let (ok, out) = git_out(folder, &["rev-parse", "--abbrev-ref", "HEAD"], timeout).await;
    let current_branch = ok
        .then(|| out.trim().to_string())
        .filter(|branch| !branch.is_empty() && branch != "HEAD");
    let mut protected_branches = vec![base.to_string()];
    let (ok, out) = git_out(
        folder,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
        timeout,
    )
    .await;
    if let Some(default) = out.trim().strip_prefix("origin/").filter(|_| ok) {
        if !protected_branches.iter().any(|b| b == default) {
            protected_branches.push(default.to_string());
        }
    }
    let (ok, out) = git_out(folder, &["config", "--get", "push.default"], timeout).await;
    let push_default = ok
        .then(|| out.trim().to_ascii_lowercase())
        .filter(|mode| !mode.is_empty());
    let mut upstream_branch = None;
    let mut branch_remote = None;
    let mut branch_push_remote = None;
    if let Some(branch) = current_branch.as_deref() {
        upstream_branch = config_value(folder, &format!("branch.{branch}.merge"))
            .await
            .map(|merge| branch_name(&merge).to_string());
        branch_remote = config_value(folder, &format!("branch.{branch}.remote")).await;
        branch_push_remote = config_value(folder, &format!("branch.{branch}.pushRemote")).await;
    }
    // The remote git picks for a push given none: the branch's
    // `pushRemote`, `remote.pushDefault`, the branch's `remote`, else
    // `origin`; for a fetch or pull, the branch's `remote`, else `origin`.
    let push_remote = match branch_push_remote {
        Some(remote) => Some(remote),
        None => config_value(folder, "remote.pushDefault")
            .await
            .or_else(|| branch_remote.clone()),
    }
    .or_else(|| Some("origin".to_string()));
    let fetch_remote = branch_remote.or_else(|| Some("origin".to_string()));
    let (ok, out) = git_out(folder, &["remote"], timeout).await;
    let listed_remotes = if ok {
        out.lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(String::from)
            .collect()
    } else {
        Vec::new()
    };
    RecoveryContext {
        remotes,
        protected_branches,
        current_branch,
        lfs_installed: which::which("git-lfs").is_ok(),
        push_default,
        upstream_branch,
        push_remote,
        fetch_remote,
        listed_remotes,
    }
}

/// The value of git config `key` in the repository in `folder`, when it is
/// set and not empty.
async fn config_value(folder: &Path, key: &str) -> Option<String> {
    let (ok, out) = git_out(folder, &["config", "--get", key], Duration::from_secs(5)).await;
    ok.then(|| out.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The remotes `git config --get-regexp '^remote\..*\.url$'` lists with a
/// URL (`remote.<name>.url <url>`, one a line): only those count as
/// configured remotes.
pub(super) fn remotes_with_a_url(config: &str) -> Vec<String> {
    let mut remotes: Vec<String> = Vec::new();
    for line in config.lines() {
        let Some((key, url)) = line.split_once(' ') else {
            continue;
        };
        let name = key
            .strip_prefix("remote.")
            .and_then(|rest| rest.strip_suffix(".url"));
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            if !url.trim().is_empty() && !remotes.iter().any(|r| r == name) {
                remotes.push(name.to_string());
            }
        }
    }
    remotes
}

/// A recovery the app agreed to run: what it runs, and the risk the app
/// rates it at.
#[derive(Debug, PartialEq, Eq)]
pub struct RecoveryCommand {
    pub bin: &'static str,
    pub args: Vec<String>,
    pub risk: RecoveryRisk,
}

impl RecoveryCommand {
    /// The command as the approval dialog shows it. No argument holds a
    /// space or a quote (the checks allow none), so this is exactly what
    /// runs, and [`vet_recovery_command`] reads it back the same.
    pub fn display(&self) -> String {
        std::iter::once(self.bin)
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The command recovery `action` runs: a named action's own, or a
/// `custom-command`'s `command` once [`vet_recovery_command`] passed it.
/// The named actions pull from or push to `origin`, which must be a remote
/// the repository has configured; a pull-rebase pulls `base`, which must be
/// a branch name. `Err` says why it is refused.
pub fn plan_recovery(
    action: &str,
    base: &str,
    command: Option<&str>,
    ctx: &RecoveryContext,
) -> Result<RecoveryCommand, String> {
    let named = |args: &[&str], risk: RecoveryRisk| {
        if !ctx.remotes.iter().any(|remote| remote == "origin") {
            return Err("the repository has no remote named origin".to_string());
        }
        Ok(RecoveryCommand {
            bin: "git",
            args: args.iter().map(|arg| arg.to_string()).collect(),
            risk,
        })
    };
    match action {
        "pull-rebase" => {
            if !is_ref_name(base) || !fleetify_core::git::is_valid_branch_name(base) {
                return Err(format!("base branch {base:?} is not a branch name"));
            }
            named(
                &["pull", "--rebase", "--end-of-options", "origin", base],
                RecoveryRisk::Medium,
            )
        }
        "force-with-lease" => named(
            &["push", "--force-with-lease", "origin", "HEAD"],
            RecoveryRisk::High,
        ),
        "set-upstream" => named(
            &["push", "-u", "origin", "HEAD"],
            push_risk(RecoveryRisk::Low, Some("HEAD"), ctx),
        ),
        "custom-command" => vet_recovery_command(command.unwrap_or(""), ctx),
        _ => Err(format!("unsupported recovery action: {action}")),
    }
}

/// `rated`, or high when the push of `refspec` (`None`: none given) goes to
/// one of [`RecoveryContext::protected_branches`], or to a branch the app
/// can't tell.
fn push_risk(rated: RecoveryRisk, refspec: Option<&str>, ctx: &RecoveryContext) -> RecoveryRisk {
    let target = match refspec {
        Some("HEAD") => ctx.current_branch.as_deref(),
        Some(spec) => Some(spec.split_once(':').map_or(spec, |(_, dst)| dst)),
        None => default_push_target(ctx),
    }
    .map(branch_name)
    .filter(|branch| *branch != "HEAD");
    match target {
        Some(branch)
            if !ctx
                .protected_branches
                .iter()
                .any(|b| branch_name(b) == branch) =>
        {
            rated
        }
        _ => RecoveryRisk::High,
    }
}

/// The branch a push with no refspec updates, as `push.default` and the
/// checked-out branch's upstream say: `None` when they don't show one
/// branch. `simple` (git's default) pushes to the upstream only when it has
/// the same name, `current` to the same name, `upstream` to the upstream;
/// `matching` pushes every branch with a namesake there.
fn default_push_target(ctx: &RecoveryContext) -> Option<&str> {
    let current = ctx.current_branch.as_deref()?;
    let upstream = ctx.upstream_branch.as_deref();
    match ctx.push_default.as_deref().unwrap_or("simple") {
        "current" => Some(current),
        "simple" => (upstream == Some(current)).then_some(current),
        "upstream" | "tracking" => upstream,
        _ => None,
    }
}

/// A branch as a refspec may name it, `main`, `heads/main` or
/// `refs/heads/main`, as `main`.
fn branch_name(spec: &str) -> &str {
    spec.strip_prefix("refs/heads/")
        .or_else(|| spec.strip_prefix("heads/"))
        .unwrap_or(spec)
}

/// Check a `custom-command` against [`RECOVERY_FORMS`]: the binary, the
/// subcommand, and every option and value. `Err` says why it is refused.
pub fn vet_recovery_command(
    command: &str,
    ctx: &RecoveryContext,
) -> Result<RecoveryCommand, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("custom-command requires a command string".into());
    }
    if command.len() > MAX_RECOVERY_COMMAND {
        return Err("command is too long (refused)".into());
    }
    if command.chars().any(char::is_control) {
        return Err("command contains control characters (refused)".into());
    }
    if has_shell_meta(command) {
        return Err("command contains shell metacharacters (refused)".into());
    }
    let tokens = tokenize_command(command);
    let Some((head, rest)) = tokens.split_first() else {
        return Err("command parsed to zero tokens".into());
    };
    let Some(bin) = RECOVERY_BINARIES
        .iter()
        .copied()
        .find(|b| *b == head.as_str())
    else {
        return Err(format!(
            "binary not allowed: {head}. Only {} are supported.",
            RECOVERY_BINARIES.join(", ")
        ));
    };
    if let Some(arg) = rest.iter().find(|arg| is_refused_arg(arg)) {
        return Err(format!("{arg} is not allowed in a recovery command"));
    }
    let Some(form) = RECOVERY_FORMS
        .iter()
        .filter(|form| {
            form.bin == bin
                && form.sub.len() <= rest.len()
                && form.sub.iter().zip(rest).all(|(want, got)| want == got)
        })
        .max_by_key(|form| form.sub.len())
    else {
        return Err(format!(
            "`{command}` is not a recovery command the app runs"
        ));
    };

    if form.needs_lfs && !ctx.lfs_installed {
        return Err("git-lfs is not installed".into());
    }

    let mut risk = form.risk;
    let mut flags_seen: Vec<&str> = Vec::new();
    let mut option_given = false;
    let mut positionals: Vec<&str> = Vec::new();
    let mut args = rest[form.sub.len()..].iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') {
            let Some(kind) = form.positional.get(positionals.len()) else {
                return Err(format!("unexpected argument {arg}"));
            };
            if !kind.accepts(arg) {
                return Err(format!("{arg} is not a valid {}", kind.describe()));
            }
            if matches!(kind, Arg::Remote) && !ctx.remotes.iter().any(|remote| remote == arg) {
                return Err(format!("{arg} is not a remote of this repository"));
            }
            positionals.push(arg);
        } else if let Some(flag) = form.flags.iter().copied().find(|f| *f == arg.as_str()) {
            if flags_seen.contains(&flag) {
                return Err(format!("{flag} is given twice"));
            }
            flags_seen.push(flag);
            if let Some((_, raised)) = RISKIER_FLAGS.iter().find(|(f, _)| *f == flag) {
                risk = risk.max(*raised);
            }
        } else if let Some((name, kind, value)) = option_value(form, arg, &mut args) {
            let Some(value) = value else {
                return Err(format!("{name} needs a value"));
            };
            if !kind.accepts(&value) {
                return Err(format!("{value} is not a valid {}", kind.describe()));
            }
            if let Some((_, raised)) = RISKIER_FLAGS.iter().find(|(f, _)| *f == name) {
                risk = risk.max(*raised);
            }
            option_given = true;
        } else {
            return Err(format!("{arg} is not an option this command may take"));
        }
    }
    if positionals.len() < form.min_positional {
        return Err(format!("`{command}` is missing an argument"));
    }
    if positionals.is_empty() {
        check_default_remote(form.default_remote, flags_seen.contains(&"--all"), ctx)?;
    }
    if form.pushes {
        risk = push_risk(risk, positionals.get(1).copied(), ctx);
    }
    if form.needs_option && !option_given {
        return Err(format!(
            "`{command}` is not a recovery command the app runs"
        ));
    }
    Ok(RecoveryCommand {
        bin,
        args: rest.to_vec(),
        risk,
    })
}

/// That the remote a form given no remote uses is a configured one
/// ([`DefaultRemote`]); with `all` (`git fetch --all`), that every remote
/// `git remote` lists is.
fn check_default_remote(
    default: DefaultRemote,
    all: bool,
    ctx: &RecoveryContext,
) -> Result<(), String> {
    let configured = |name: &str| ctx.remotes.iter().any(|remote| remote == name);
    let resolved = match default {
        DefaultRemote::None => return Ok(()),
        DefaultRemote::Fetch if all => {
            return match ctx.listed_remotes.iter().find(|name| !configured(name)) {
                Some(name) => Err(format!(
                    "--all would fetch {name}, which is not a remote of this repository with a URL"
                )),
                None => Ok(()),
            };
        }
        DefaultRemote::Push => ctx.push_remote.as_deref(),
        DefaultRemote::Fetch => ctx.fetch_remote.as_deref(),
    };
    match resolved {
        Some(name) if configured(name) => Ok(()),
        Some(name) => Err(format!(
            "it would use {name}, which is not a remote of this repository with a URL"
        )),
        None => Err("the remote it would use can't be told".into()),
    }
}

/// `arg` as one of `form`'s options: its name, what its value may be, and the
/// value, from `--name=value` or from the argument after it (`None` when
/// there is none). `None` when `arg` is none of them.
fn option_value<'a>(
    form: &RecoveryForm,
    arg: &str,
    rest: &mut impl Iterator<Item = &'a String>,
) -> Option<(&'static str, Arg, Option<String>)> {
    form.options.iter().find_map(|&(name, kind)| {
        if arg == name {
            Some((name, kind, rest.next().cloned()))
        } else if name.starts_with("--") {
            let value = arg.strip_prefix(name)?.strip_prefix('=')?;
            Some((name, kind, Some(value.to_string())))
        } else {
            None
        }
    })
}

/// Whether `arg` is one of [`REFUSED_ARGS`]: alone, as `--name=value` for a
/// long option, or with its value attached for a short one (`-cname=value`).
fn is_refused_arg(arg: &str) -> bool {
    REFUSED_ARGS.iter().any(|refused| {
        if arg == *refused {
            return true;
        }
        let Some(rest) = arg.strip_prefix(refused) else {
            return false;
        };
        if refused.starts_with("--") {
            rest.starts_with('=')
        } else {
            refused.starts_with('-')
        }
    })
}

/// A remote's name: letters, digits, `.`, `_` and `-`, not starting with
/// `-` or `.`. Never a URL (`:`) or a path (`/`), which git would push to or
/// fetch from as given.
fn is_remote_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A branch name git accepts (a stricter `check-ref-format --branch`), or
/// `HEAD`: letters, digits, `.`, `_`, `-` and `/`, not starting with `-`,
/// with no `..`, `//` or `@{`, no part starting with `.`, and not ending in
/// `/`, `.` or `.lock`.
pub fn is_ref_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        && !s.contains("..")
        && !s.contains("//")
        && !s.contains("/.")
        && !s.ends_with('/')
        && !s.ends_with('.')
        && !s.ends_with(".lock")
}

/// A host name: letters, digits, `.` and `-`, starting with a letter or
/// digit, with no `..`.
fn is_host_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        && !s.contains("..")
}

/// One half of `OWNER/REPO`: letters, digits, `.`, `_` and `-`, not starting
/// with `-`, and neither `.` nor `..`.
fn is_repo_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('-')
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The risk the approval dialog shows: the app's own rating of what the
/// recovery runs (`planned`; `None` runs nothing), raised to `model`'s when
/// the model rated it higher, never lowered.
pub fn recovery_risk(planned: Option<&RecoveryCommand>, model: Option<&str>) -> RecoveryRisk {
    let rated = planned.map_or(RecoveryRisk::Low, |planned| planned.risk);
    rated.max(
        model
            .and_then(RecoveryRisk::parse)
            .unwrap_or(RecoveryRisk::Low),
    )
}

/// The custom commands the app runs, for the diagnosis prompt: `git fetch`,
/// `gh auth refresh`, …
pub(super) fn recovery_forms_for_prompt() -> String {
    RECOVERY_FORMS
        .iter()
        .map(|form| format!("`{} {}`", form.bin, form.sub.join(" ")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Tokenise a `custom-command` string: whitespace splits, double quotes with
/// backslash escapes, single quotes as literals. Used by applyRecovery
/// only — its caller has already ruled out shell-meta.
pub fn tokenize_command(input: &str) -> Vec<String> {
    enum Mode {
        Ws,
        Tok,
        Dq,
        Sq,
    }
    let mut out: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut mode = Mode::Ws;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match mode {
            Mode::Ws => {
                if c.is_whitespace() {
                    continue;
                }
                if c == '"' {
                    mode = Mode::Dq;
                    buf.clear();
                    continue;
                }
                if c == '\'' {
                    mode = Mode::Sq;
                    buf.clear();
                    continue;
                }
                mode = Mode::Tok;
                buf.push(c);
            }
            Mode::Tok => {
                if c.is_whitespace() {
                    out.push(std::mem::take(&mut buf));
                    mode = Mode::Ws;
                    continue;
                }
                if c == '"' {
                    mode = Mode::Dq;
                    continue;
                }
                if c == '\'' {
                    mode = Mode::Sq;
                    continue;
                }
                buf.push(c);
            }
            Mode::Dq => {
                if c == '"' {
                    mode = Mode::Tok;
                    continue;
                }
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        buf.push(next);
                    }
                    continue;
                }
                buf.push(c);
            }
            Mode::Sq => {
                if c == '\'' {
                    mode = Mode::Tok;
                    continue;
                }
                buf.push(c);
            }
        }
    }
    if !buf.is_empty() {
        out.push(buf);
    }
    out
}
