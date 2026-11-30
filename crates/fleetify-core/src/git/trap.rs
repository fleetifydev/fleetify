//! A repository whose config names commands, for tests of git calls.
//!
//! [`TrapRepo::create`] makes `repo/` (one commit, a modified file and a
//! branch), a bare `origin.git/` it pushed to, and `markers/`. It then sets the
//! repo's config the way a folder from somewhere else could: an fsmonitor, an
//! external diff, a diff driver, a textconv, a clean and smudge filter, an
//! upload-pack and receive-pack, and a hook for every event git runs one on.
//! Each of them, when git runs it, creates a file of its own name in
//! `markers/`, so a test runs its git calls and checks that `markers/` is
//! still empty.
//!
//! The setup runs plain git, before the config is set. Git runs these commands
//! through its own `sh`, Git for Windows' included.

use std::path::{Path, PathBuf};

/// The hooks the repo has, one marker each.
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

/// A repository whose config runs commands that leave markers.
pub struct TrapRepo {
    /// The working tree, on branch `main`, with `a.txt` (which the filter and
    /// the diff driver apply to) and `b.md` (which the external diff applies
    /// to) modified.
    pub repo: PathBuf,
    /// The bare repository `origin` points at; it holds `main`.
    pub origin: PathBuf,
    markers: PathBuf,
}

impl TrapRepo {
    /// Make the repositories under `dir`, which must be empty.
    pub fn create(dir: &Path) -> Self {
        let repo = dir.join("repo");
        let origin = dir.join("origin.git");
        let markers = dir.join("markers");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&markers).unwrap();

        plain(dir, &["init", "-q", "--bare", "origin.git"]);
        plain(&repo, &["init", "-q", "-b", "main"]);
        plain(&repo, &["config", "user.name", "Trap"]);
        plain(&repo, &["config", "user.email", "trap@example.com"]);
        plain(&repo, &["config", "commit.gpgSign", "false"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("b.md"), "one\n").unwrap();
        std::fs::write(repo.join(".gitattributes"), "*.txt filter=trap diff=trap\n").unwrap();
        plain(&repo, &["add", "-A"]);
        plain(&repo, &["commit", "-q", "-m", "init"]);
        plain(&repo, &["branch", "feature"]);
        plain(&repo, &["remote", "add", "origin", &slashes(&origin)]);
        plain(&repo, &["push", "-q", "origin", "main"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        std::fs::write(repo.join("b.md"), "two\n").unwrap();

        let touch = |name: &str| format!("touch '{}'", slashes(&markers.join(name)));
        let config = [
            ("core.fsmonitor", format!("{}; false", touch("fsmonitor"))),
            ("diff.external", format!("{}; true", touch("diff-external"))),
            (
                "diff.trap.command",
                format!("{}; true", touch("diff-command")),
            ),
            ("diff.trap.textconv", format!("{}; cat", touch("textconv"))),
            (
                "filter.trap.clean",
                format!("{}; cat", touch("filter-clean")),
            ),
            (
                "filter.trap.smudge",
                format!("{}; cat", touch("filter-smudge")),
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
        for (key, value) in &config {
            plain(&repo, &["config", key, value]);
        }
        let hooks = repo.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        for hook in HOOKS {
            let path = hooks.join(hook);
            let marker = slashes(&markers.join(format!("hook-{hook}")));
            std::fs::write(&path, format!("#!/bin/sh\ntouch '{marker}'\nexit 0\n")).unwrap();
            make_executable(&path);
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

    /// Remove every marker.
    pub fn clear(&self) {
        for name in self.markers() {
            std::fs::remove_file(self.markers.join(name)).unwrap();
        }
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

/// Run plain git in `dir` for the setup, and fail on an error.
fn plain(dir: &Path, args: &[&str]) {
    let out = crate::process::command("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "setup: git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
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
