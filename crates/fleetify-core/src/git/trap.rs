//! A repository whose config names commands, for tests of git calls.
//!
//! [`TrapRepo::create`] makes `repo/` (commits on `main`, branches `feature`
//! and `side`, and modified files), a bare `origin.git/` it pushed to, and
//! `markers/`. It then sets the repo's config the way a folder from somewhere
//! else could: an fsmonitor, an external diff, a diff driver, a textconv, an
//! ssh command, a credential helper, a gpg program, a merge driver, an
//! upload-pack and receive-pack, an included config file, clean and smudge
//! filters, and a hook for every event git runs one on, in the repo
//! and in `origin.git`. Each of them, when git runs it, creates a file of its
//! own name in `markers/`, so a test runs its git calls and checks that
//! `markers/` is still empty.
//!
//! The repo also has an "encrypting" filter of its own, `crypt` (rot13, on
//! `*.secret`), which leaves no marker: a call that skips it would store the
//! plain text, which [`TrapRepo::staged`] shows.
//!
//! [`TrapRepo::create_without_filters`] leaves the filters out, for the calls
//! that write: git refuses to write a file whose filter it may not run.
//!
//! The setup runs git through [`isolated`], before the config is set. Git
//! runs these commands through its own `sh`, Git for Windows' included.

use std::path::{Path, PathBuf};

/// The hooks the repo has, one marker each (`hook-<name>`).
pub const HOOKS: &[&str] = &[
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "post-checkout",
    "post-merge",
    "pre-push",
    "post-rewrite",
    "post-index-change",
    "reference-transaction",
    "pre-auto-gc",
];

/// The hooks `origin.git` has, one marker each (`origin-<name>`): a push to
/// a repository on disk runs them.
pub const ORIGIN_HOOKS: &[&str] = &[
    "pre-receive",
    "update",
    "post-receive",
    "post-update",
    "reference-transaction",
];

/// The remote whose URL takes the ssh transport, which the repo's ssh
/// command serves: a port nothing listens on, so a real ssh fails at once.
pub const SSH_REMOTE: &str = "sshtrap";

/// A repository whose config runs commands that leave markers.
pub struct TrapRepo {
    /// The working tree, on branch `main`, with `a.txt` (filter and diff
    /// driver `trap`), `b.md` (the external diff), `c.inc` (a filter from an
    /// included file) and `e.secret` (`crypt`) modified. `m.dat` (merge driver `trap`) differs on `main` and `side`.
    pub repo: PathBuf,
    /// The bare repository `origin` points at; it holds `main`.
    pub origin: PathBuf,
    markers: PathBuf,
}

impl TrapRepo {
    /// Make the repositories under `dir`, which must be empty, with every
    /// trap set.
    pub fn create(dir: &Path) -> Self {
        Self::build(dir, true)
    }

    /// [`TrapRepo::create`] with no filter in the repo's config (and none on
    /// `e.secret`), so that writes go through.
    pub fn create_without_filters(dir: &Path) -> Self {
        Self::build(dir, false)
    }

    fn build(dir: &Path, filters: bool) -> Self {
        let repo = dir.join("repo");
        let origin = dir.join("origin.git");
        let markers = dir.join("markers");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&markers).unwrap();
        let write = |name: &str, text: &str| std::fs::write(repo.join(name), text).unwrap();

        setup(dir, &["init", "-q", "--bare", "origin.git"]);
        setup(&repo, &["init", "-q", "-b", "main"]);
        setup(&repo, &["config", "user.name", "Trap"]);
        setup(&repo, &["config", "user.email", "trap@example.com"]);
        setup(&repo, &["config", "commit.gpgSign", "false"]);
        if filters {
            // rot13: what lands in the repository isn't the file's text.
            setup(&repo, &["config", "filter.crypt.clean", "tr a-z n-za-m"]);
            setup(&repo, &["config", "filter.crypt.smudge", "tr a-z n-za-m"]);
            setup(&repo, &["config", "filter.crypt.required", "true"]);
        }
        for name in ["a.txt", "b.md", "c.inc", "e.secret", "m.dat"] {
            write(name, "one\n");
        }
        write(
            ".gitattributes",
            "*.txt filter=trap diff=trap\n*.inc filter=inc\n*.secret filter=crypt\n\
             *.dat merge=trap\n",
        );
        setup(&repo, &["add", "-A"]);
        setup(&repo, &["commit", "-q", "-m", "init"]);
        setup(&repo, &["branch", "feature"]);
        setup(&repo, &["checkout", "-q", "-b", "side"]);
        write("m.dat", "side\n");
        setup(&repo, &["commit", "-q", "-am", "side"]);
        setup(&repo, &["checkout", "-q", "main"]);
        write("m.dat", "main\n");
        setup(&repo, &["commit", "-q", "-am", "main"]);
        setup(&repo, &["remote", "add", "origin", &slashes(&origin)]);
        setup(
            &repo,
            &["remote", "add", SSH_REMOTE, "ssh://127.0.0.1:1/trap"],
        );
        setup(&repo, &["push", "-q", "origin", "main"]);
        for name in ["a.txt", "b.md", "c.inc", "e.secret"] {
            write(name, "two\n");
        }

        let touch = |name: &str| format!("touch '{}'", slashes(&markers.join(name)));
        // git runs gpg.program as a program, not through the shell.
        let gpg = dir.join("gpg-program.sh");
        std::fs::write(
            &gpg,
            format!("#!/bin/sh\n{}\nexit 1\n", touch("gpg-program")),
        )
        .unwrap();
        make_executable(&gpg);
        let mut config = vec![
            ("core.fsmonitor", format!("{}; false", touch("fsmonitor"))),
            ("diff.external", format!("{}; true", touch("diff-external"))),
            (
                "diff.trap.command",
                format!("{}; true", touch("diff-command")),
            ),
            ("diff.trap.textconv", format!("{}; cat", touch("textconv"))),
            (
                "core.sshCommand",
                format!("{}; false", touch("ssh-command")),
            ),
            (
                "credential.helper",
                format!("!{}; false", touch("credential-helper")),
            ),
            ("gpg.program", slashes(&gpg)),
            (
                "merge.trap.driver",
                format!("{}; false", touch("merge-driver")),
            ),
            (
                "remote.origin.uploadpack",
                format!("{}; git-upload-pack", touch("upload-pack")),
            ),
            (
                "remote.origin.receivepack",
                format!("{}; git-receive-pack", touch("receive-pack")),
            ),
        ];
        if filters {
            let included = dir.join("included.cfg");
            std::fs::write(
                &included,
                format!(
                    "[filter \"inc\"]\n\tclean = {}; cat\n",
                    touch("include-clean")
                ),
            )
            .unwrap();
            config.extend([
                (
                    "filter.trap.clean",
                    format!("{}; cat", touch("filter-clean")),
                ),
                (
                    "filter.trap.smudge",
                    format!("{}; cat", touch("filter-smudge")),
                ),
                ("include.path", slashes(&included)),
            ]);
        }
        for (key, value) in &config {
            setup(&repo, &["config", key, value]);
        }
        // A push to origin runs receive-pack's automatic maintenance, and
        // with an unreachable object to weigh, gc runs origin's
        // recentObjectsHook. Since git 2.54 that maintenance repacks
        // geometrically by default, which runs no gc, so the `gc` strategy
        // (git 2.52 on; older git runs gc anyway) is set.
        let dangling = dir.join("dangling");
        std::fs::write(&dangling, "unreachable\n").unwrap();
        setup(&origin, &["hash-object", "-w", &slashes(&dangling)]);
        setup(&origin, &["repack", "-q", "-d"]);
        let gc_hook = touch("origin-gc-hook");
        for (key, value) in [
            ("transfer.unpackLimit", "1"),
            ("maintenance.strategy", "gc"),
            ("gc.autoPackLimit", "1"),
            ("gc.autoDetach", "false"),
            ("gc.pruneExpire", "now"),
            ("gc.recentObjectsHook", gc_hook.as_str()),
        ] {
            setup(&origin, &["config", key, value]);
        }
        let marker = |name: String| slashes(&markers.join(name));
        for hook in HOOKS {
            plant_hook(
                &repo.join(".git/hooks"),
                hook,
                &marker(format!("hook-{hook}")),
            );
        }
        for hook in ORIGIN_HOOKS {
            plant_hook(
                &origin.join("hooks"),
                hook,
                &marker(format!("origin-{hook}")),
            );
        }

        Self {
            repo,
            origin,
            markers,
        }
    }

    /// The names of the markers present, sorted.
    pub fn markers(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.markers)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The path a command named `name` leaves its marker at.
    pub fn marker(&self, name: &str) -> PathBuf {
        self.markers.join(name)
    }

    /// Remove every marker.
    pub fn clear(&self) {
        for name in self.markers() {
            std::fs::remove_file(self.markers.join(name)).unwrap();
        }
    }

    /// What the index holds for `path`. (Reading the index would run the
    /// fsmonitor.)
    pub fn staged(&self, path: &str) -> String {
        let out = isolated(&self.repo)
            .args([
                "-c",
                "core.fsmonitor=false",
                "cat-file",
                "-p",
                &format!(":{path}"),
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Fail when any marker is present: `what` ran a command the repo's
    /// config named.
    #[track_caller]
    pub fn assert_untouched(&self, what: &str) {
        let markers = self.markers();
        assert!(
            markers.is_empty(),
            "{what} ran commands from the repo's config: {markers:?}"
        );
    }
}

/// Plain git in `dir`, with none of the user's or the system's config and
/// no prompt: the setup, and tests of what plain git does.
pub fn isolated(dir: &Path) -> std::process::Command {
    let mut command = crate::process::command("git");
    command
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", empty_config())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// Point this process's git at an empty global config and no system config,
/// once: for a test binary whose tests may all run that way, so that the
/// developer's own config (a global hooks path, a filter, a helper) changes
/// no result. The git calls under test then read it too.
pub fn isolate_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::env::set_var("GIT_CONFIG_GLOBAL", empty_config());
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    });
}

/// An empty file, for `GIT_CONFIG_GLOBAL`.
fn empty_config() -> &'static Path {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("fleetify-git-trap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gitconfig");
        std::fs::write(&path, "").unwrap();
        path
    })
}

/// Run isolated git in `dir` for the setup, and fail on an error.
fn setup(dir: &Path, args: &[&str]) {
    let out = isolated(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "setup: git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A hook `name` in `hooks` that creates `marker`.
fn plant_hook(hooks: &Path, name: &str, marker: &str) {
    std::fs::create_dir_all(hooks).unwrap();
    let path = hooks.join(name);
    std::fs::write(&path, format!("#!/bin/sh\ntouch '{marker}'\nexit 0\n")).unwrap();
    make_executable(&path);
}

/// `path` with forward slashes, which Git for Windows' `sh` takes as well.
fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Mark a hook executable. Git for Windows runs a hook file whatever its mode.
fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _ = path;
}
