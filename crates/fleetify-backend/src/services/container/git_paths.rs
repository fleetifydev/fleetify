//! The places inside a workspace that git on the host reads or runs from, so
//! a container Fleetify starts gets them read-only.
//!
//! The workspace is mounted read-write: the agent edits the real checkout.
//! But host git takes instructions from files in it. `.git` holds the
//! config and hooks. A worktree's or a submodule's `.git` file says where
//! its repository is. `core.hooksPath` can name a folder in the checkout
//! (Husky's `.husky/_`), and `include.path` can pull in a config file from
//! it. Each of these that exists inside the workspace is mounted read-only
//! on top of it (`lifecycle::run_argv`).
//!
//! Found on the host before the container starts, because mounts are fixed
//! then. The git calls here only read config; they run nothing it names.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::services::worktree::WORKTREES_DIRNAME;

/// Folders that hold other sessions' worktrees when the session runs on the
/// main checkout: Fleetify's own, and Claude Code's.
pub const WORKTREE_FOLDERS: &[&str] = &[WORKTREES_DIRNAME, ".claude/worktrees"];

/// What the effective git config says, read on the host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitConfigFacts {
    /// `core.hooksPath`, resolved to an absolute path.
    pub hooks_path: Option<PathBuf>,
    /// Every config file that contributed a value (`.git/config`, the
    /// global one, and whatever `include.path` pulled in).
    pub config_files: Vec<PathBuf>,
}

/// What to mount read-only, and what to tell the user about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadonlyPlan {
    /// Workspace-relative paths (`/`-separated) to mount read-only.
    pub paths: Vec<String>,
    /// Paths that should have been mounted and weren't, said in a way that
    /// never names where a link leads.
    pub notes: Vec<String>,
}

/// What to mount read-only for `workdir`: every listed path that resolves
/// inside the workspace, as the path it resolves to, never the workspace
/// itself, and nothing that already sits under another listed path.
///
/// A path that sits in the workspace but leads outside it through a link
/// is skipped, with a note: Docker follows links, so mounting it would put
/// that host folder inside the container. Mounting the resolved place
/// keeps that place read-only, but a link inside the workspace can still be
/// changed by the container.
pub fn readonly_paths(workdir: &Path, facts: &GitConfigFacts) -> ReadonlyPlan {
    let mut plan = ReadonlyPlan::default();
    let Ok(root) = std::fs::canonicalize(workdir) else {
        return plan;
    };
    let dot_git = workdir.join(".git");
    let mut found: Vec<PathBuf> = vec![dot_git.clone()];

    // The repository folder: `.git` itself, or the folder a `.git` file
    // points at.
    let git_dir = if dot_git.is_dir() {
        Some(dot_git.clone())
    } else if dot_git.is_file() {
        let target = gitdir_target(&dot_git);
        found.extend(target.clone());
        target
    } else {
        None
    };

    // Worktrees the repository knows of: each `worktrees/<id>/gitdir` names
    // that worktree's `.git` file.
    if let Some(dir) = &git_dir {
        if let Ok(entries) = std::fs::read_dir(dir.join("worktrees")) {
            for entry in entries.flatten() {
                let base = entry.path();
                if let Ok(text) = std::fs::read_to_string(base.join("gitdir")) {
                    let pointer = text.trim();
                    if !pointer.is_empty() {
                        found.push(resolve_config_path(pointer, &base));
                    }
                }
            }
        }
    }

    // The folders other sessions' worktrees go in, whole, so a worktree
    // added after the container started is covered too.
    for folder in WORKTREE_FOLDERS {
        found.push(join_rel(workdir, folder));
    }

    // Submodules, one level deep: each one's `.git` file.
    if let Ok(text) = std::fs::read_to_string(workdir.join(".gitmodules")) {
        for path in gitmodules_paths(&text) {
            found.push(join_rel(workdir, &path).join(".git"));
        }
    }

    found.extend(facts.hooks_path.iter().cloned());
    found.extend(facts.config_files.iter().cloned());

    let mut rels: Vec<String> = Vec::new();
    for path in &found {
        match place(workdir, &root, path) {
            Place::Inside(rel) if rel.contains(':') => note(
                &mut plan.notes,
                format!(
                    "`{rel}` has a `:` in its name, which a container mount can't carry, so \
                     it isn't read-only in the container."
                ),
            ),
            Place::Inside(rel) => rels.push(rel),
            Place::Escapes(rel) => note(
                &mut plan.notes,
                format!(
                    "`{rel}` leads outside the project through a link, so it isn't mounted \
                     into the container."
                ),
            ),
            Place::Outside | Place::Missing(_) => {}
        }
    }
    rels.sort();
    rels.dedup();
    // Sorted, a folder comes before anything inside it.
    for rel in rels {
        if !plan.paths.iter().any(|o| rel.starts_with(&format!("{o}/"))) {
            plan.paths.push(rel);
        }
    }
    plan
}

fn note(notes: &mut Vec<String>, text: String) {
    if !notes.contains(&text) {
        notes.push(text);
    }
}

/// Where a listed path sits, judged by its place in the workspace and by
/// where it really resolves.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    /// Not in the workspace at all, or the workspace itself.
    Outside,
    /// In the workspace, resolving inside it: the resolved relative path.
    Inside(String),
    /// In the workspace, but resolving outside it through a link (or a link
    /// that leads nowhere): the path as it sits in the workspace.
    Escapes(String),
    /// In the workspace, not there.
    Missing(String),
}

fn place(workdir: &Path, root: &Path, path: &Path) -> Place {
    let Some(lexical) = lexical_rel(workdir, root, path).filter(|r| !r.is_empty()) else {
        return Place::Outside;
    };
    let full = join_rel(root, &lexical);
    if let Ok(real) = std::fs::canonicalize(&full) {
        return match rel_of(root, &real) {
            Some(rel) if !rel.is_empty() => Place::Inside(rel),
            Some(_) => Place::Outside,
            None => Place::Escapes(lexical),
        };
    }
    // Not there. The nearest thing on the way that is decides: a link that
    // leads outside or nowhere means the path escapes.
    let mut probe = full.as_path();
    loop {
        if std::fs::symlink_metadata(probe).is_ok() {
            return match std::fs::canonicalize(probe)
                .ok()
                .and_then(|real| rel_of(root, &real))
            {
                Some(_) => Place::Missing(lexical),
                None => Place::Escapes(lexical),
            };
        }
        match probe.parent() {
            Some(parent) => probe = parent,
            None => return Place::Missing(lexical),
        }
    }
}

/// `path`, with `.` and `..` worked out on the text alone, relative to the
/// workspace as named (`workdir`) or as resolved (`root`). `Some("")` for
/// the workspace itself.
fn lexical_rel(workdir: &Path, root: &Path, path: &Path) -> Option<String> {
    let path = lexical(path);
    let rel = path
        .strip_prefix(lexical(workdir))
        .or_else(|_| path.strip_prefix(root))
        .ok()?;
    slash_path(rel)
}

fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `real` relative to `root`, `/`-separated; `None` outside it.
fn rel_of(root: &Path, real: &Path) -> Option<String> {
    slash_path(real.strip_prefix(root).ok()?)
}

fn slash_path(rel: &Path) -> Option<String> {
    let parts = rel
        .components()
        .map(|c| match c {
            Component::Normal(part) => part.to_str().map(str::to_string),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

/// `workdir` joined with a `/`-separated relative path, part by part, so
/// the separators are the host's own.
fn join_rel(workdir: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|part| !part.is_empty())
        .fold(workdir.to_path_buf(), |path, part| path.join(part))
}

/// Where a `.git` file points (`gitdir: <path>`), resolved against the
/// file's folder.
fn gitdir_target(dot_git_file: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dot_git_file).ok()?;
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))?
        .trim();
    if value.is_empty() {
        return None;
    }
    Some(resolve_config_path(value, dot_git_file.parent()?))
}

/// The `path = …` values of a `.gitmodules` file. A quoted value runs to
/// its closing quote; an unquoted one stops at a `#` or `;` comment.
fn gitmodules_paths(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.trim() != "path" {
                return None;
            }
            let value = value.trim();
            let value = match value.strip_prefix('"') {
                Some(rest) => rest.split('"').next().unwrap_or(""),
                None => value.split(['#', ';']).next().unwrap_or("").trim(),
            };
            (!value.is_empty()).then(|| value.to_string())
        })
        .collect()
}

/// A path from git config or a git pointer file: absolute as it stands,
/// relative to `base` otherwise.
pub fn resolve_config_path(value: &str, base: &Path) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// The config files named by `git config --list --show-origin --name-only
/// -z`, whose output alternates `file:<path>` and a key, NUL-separated. A
/// relative path is relative to `cwd`, the folder git ran in. Origins that
/// aren't files (`command line:`, `blob:`) are skipped.
pub fn config_origin_files(output: &str, cwd: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut fields = output.split('\0');
    while let Some(origin) = fields.next() {
        let _key = fields.next();
        if let Some(path) = origin.strip_prefix("file:").filter(|p| !p.is_empty()) {
            let path = resolve_config_path(path, cwd);
            if !files.contains(&path) {
                files.push(path);
            }
        }
    }
    files
}

/// On a repository's main checkout, make sure Fleetify's worktree folder
/// exists before the container starts, so [`readonly_paths`] lists it and
/// the worktrees later sessions add there are covered. An empty folder is
/// invisible to git. A worktree's own worktrees live in the main checkout,
/// so nothing is made there.
pub fn prepare_worktree_folder(workdir: &Path) {
    if workdir.join(".git").is_dir() {
        let _ = std::fs::create_dir_all(workdir.join(WORKTREES_DIRNAME));
    }
}

/// Read [`GitConfigFacts`] for `workdir` from the host's git: the
/// effective `core.hooksPath` (global included) and the config files that
/// contributed. Config reads only. Anything git can't answer is left out.
pub async fn read_config_facts(workdir: &Path) -> GitConfigFacts {
    let hooks = git_read(
        workdir,
        &["config", "--type=path", "--get", "core.hooksPath"],
    )
    .await
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty());
    let hooks_path = match hooks {
        Some(value) if Path::new(&value).is_absolute() => Some(PathBuf::from(value)),
        Some(value) => {
            // Git runs hooks from the top of the working tree, so a relative
            // hooks path is relative to it.
            let top = git_read(workdir, &["rev-parse", "--show-toplevel"])
                .await
                .map(|t| PathBuf::from(t.trim()))
                .filter(|t| !t.as_os_str().is_empty())
                .unwrap_or_else(|| workdir.to_path_buf());
            Some(resolve_config_path(&value, &top))
        }
        None => None,
    };
    let config_files = git_read(
        workdir,
        &["config", "--list", "--show-origin", "--name-only", "-z"],
    )
    .await
    .map(|out| config_origin_files(&out, workdir))
    .unwrap_or_default();
    GitConfigFacts {
        hooks_path,
        config_files,
    }
}

/// One read-only git query in `workdir`: its stdout when it succeeds.
async fn git_read(workdir: &Path, args: &[&str]) -> Option<String> {
    let child = fleetify_core::process::tokio_command("git")
        .arg("-C")
        .arg(workdir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let out = tokio::time::timeout(Duration::from_secs(10), child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn none() -> GitConfigFacts {
        GitConfigFacts::default()
    }

    fn paths(workdir: &Path, facts: &GitConfigFacts) -> Vec<String> {
        readonly_paths(workdir, facts).paths
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn canon(p: &Path) -> PathBuf {
        fs::canonicalize(p).unwrap()
    }

    #[test]
    fn a_plain_folder_needs_nothing_read_only() {
        let dir = tempfile::tempdir().unwrap();
        assert!(paths(dir.path(), &none()).is_empty());
    }

    #[test]
    fn a_repository_gets_its_git_folder() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        assert_eq!(paths(dir.path(), &none()), [".git"]);
    }

    /// Husky points `core.hooksPath` at `.husky/_`, which is gitignored, and
    /// the hooks there run on the host at the next commit.
    #[test]
    fn a_hooks_folder_inside_the_workspace_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::create_dir_all(dir.path().join(".husky/_")).unwrap();
        let facts = GitConfigFacts {
            hooks_path: Some(dir.path().join(".husky/_")),
            ..none()
        };
        assert_eq!(paths(dir.path(), &facts), [".git", ".husky/_"]);
    }

    /// The default `.git/hooks` is already covered by `.git`; a folder
    /// outside the workspace, a missing one, or the workspace itself is not
    /// listed. Mounting the workspace read-only would stop the agent.
    #[test]
    fn hooks_folders_outside_missing_covered_or_the_root_are_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git/hooks")).unwrap();
        let outside = tempfile::tempdir().unwrap();
        for hooks in [
            dir.path().join(".git/hooks"),
            outside.path().to_path_buf(),
            dir.path().join("no-such-folder"),
            dir.path().to_path_buf(),
        ] {
            let facts = GitConfigFacts {
                hooks_path: Some(hooks.clone()),
                ..none()
            };
            assert_eq!(paths(dir.path(), &facts), [".git"], "{}", hooks.display());
        }
    }

    /// On the main checkout, other sessions' worktrees sit in these folders,
    /// each with a `.git` file host git follows. The whole folder goes in,
    /// so a worktree added later is covered too.
    #[test]
    fn worktree_folders_are_listed_when_present() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        assert_eq!(paths(dir.path(), &none()), [".git"]);
        fs::create_dir_all(dir.path().join(".fleetify-worktrees/abc")).unwrap();
        fs::create_dir_all(dir.path().join(".claude/worktrees/x")).unwrap();
        assert_eq!(
            paths(dir.path(), &none()),
            [".claude/worktrees", ".fleetify-worktrees", ".git"]
        );
    }

    /// A worktree elsewhere in the checkout is found through the
    /// repository's own list (`.git/worktrees/*/gitdir`), and its `.git`
    /// file is listed. One outside the workspace, or in a folder already
    /// listed, adds nothing.
    #[test]
    fn worktrees_the_repository_lists_are_listed_by_their_git_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let outside = tempfile::tempdir().unwrap();
        write(&root.join("custom/wt/.git"), "gitdir: x\n");
        write(&root.join(".fleetify-worktrees/abc/.git"), "gitdir: y\n");
        write(&outside.path().join(".git"), "gitdir: z\n");
        for (name, target) in [
            ("custom", root.join("custom/wt/.git")),
            ("fleet", root.join(".fleetify-worktrees/abc/.git")),
            ("away", outside.path().join(".git")),
        ] {
            write(
                &root.join(format!(".git/worktrees/{name}/gitdir")),
                &format!("{}\n", target.display()),
            );
        }
        // A relative entry (`worktree.useRelativePaths`) is relative to its
        // own folder in `.git/worktrees`.
        write(&root.join("rel/wt/.git"), "gitdir: w\n");
        write(
            &root.join(".git/worktrees/rel/gitdir"),
            "../../../rel/wt/.git\n",
        );
        assert_eq!(
            paths(root, &none()),
            [
                ".fleetify-worktrees",
                ".git",
                "custom/wt/.git",
                "rel/wt/.git"
            ]
        );
    }

    /// When the root `.git` is a file whose target sits in the workspace
    /// (`git init --separate-git-dir` into the checkout), that target is the
    /// repository and goes in too. A worktree's target is outside.
    #[test]
    fn a_root_git_file_brings_its_target_when_it_is_inside() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".realgit")).unwrap();
        write(&dir.path().join(".git"), "gitdir: .realgit\n");
        assert_eq!(paths(dir.path(), &none()), [".git", ".realgit"]);

        let wt = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        fs::create_dir_all(repo.path().join(".git/worktrees/w")).unwrap();
        write(
            &wt.path().join(".git"),
            &format!(
                "gitdir: {}\n",
                repo.path().join(".git/worktrees/w").display()
            ),
        );
        assert_eq!(paths(wt.path(), &none()), [".git"]);
    }

    /// Each submodule's `.git` file says where its repository is.
    /// `.gitmodules` is checkout content, so a path that leaves the
    /// workspace or has no `.git` adds nothing.
    #[test]
    fn submodule_git_files_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join(".git")).unwrap();
        write(&root.join("libs/a/.git"), "gitdir: ../../.git/modules/a\n");
        write(
            &root.join("vendor/b c/.git"),
            "gitdir: ../../.git/modules/b\n",
        );
        fs::create_dir_all(root.join("libs/nogit")).unwrap();
        write(
            &root.join(".gitmodules"),
            "[submodule \"a\"]\n\tpath = libs/a\n\turl = x\n\
             [submodule \"b\"]\n\tpath = \"vendor/b c\"\n\
             [submodule \"c\"]\n\tpath = libs/nogit\n\
             [submodule \"d\"]\n\tpath = ../escape\n",
        );
        assert_eq!(
            paths(root, &none()),
            [".git", "libs/a/.git", "vendor/b c/.git"]
        );
    }

    /// A config file `include.path` pulls in from the checkout is read by
    /// host git like `.git/config` itself.
    #[test]
    fn included_config_files_inside_the_workspace_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join(".git")).unwrap();
        write(&root.join(".git/config"), "");
        write(&root.join(".gitconfig"), "");
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("global"), "");
        let facts = GitConfigFacts {
            config_files: vec![
                root.join(".git/config"),
                root.join(".git/../.gitconfig"),
                outside.path().join("global"),
            ],
            ..none()
        };
        assert_eq!(paths(root, &facts), [".git", ".gitconfig"]);
    }

    /// Against the real git: the hooks path comes back resolved against the
    /// checkout, and a config file pulled in with `include.path` is named.
    #[tokio::test]
    async fn the_effective_hooks_path_and_included_files_are_read_from_git() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let ok = fleetify_core::process::command("git")
                .arg("-C")
                .arg(root)
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        write(&root.join(".gitconfig"), "[core]\n\thooksPath = .husky/_\n");
        fs::create_dir_all(root.join(".husky/_")).unwrap();
        git(&["config", "include.path", "../.gitconfig"]);

        let facts = read_config_facts(root).await;
        let hooks = facts.hooks_path.clone().expect("hooks path");
        assert_eq!(canon(&hooks), canon(&root.join(".husky/_")));
        let wanted = canon(&root.join(".gitconfig"));
        assert!(
            facts
                .config_files
                .iter()
                .any(|f| fs::canonicalize(f).ok().as_ref() == Some(&wanted)),
            "{:?}",
            facts.config_files
        );
        assert_eq!(paths(root, &facts), [".git", ".gitconfig", ".husky/_"]);
    }

    /// On a repository's main checkout, Fleetify's worktree folder is made
    /// before the container starts, so it can go in read-only and cover the
    /// worktrees later sessions add. Not in a plain folder, and not in a
    /// worktree, whose own worktrees live in the main checkout.
    #[test]
    fn the_worktree_folder_is_made_only_on_a_main_checkout() {
        let repo = tempfile::tempdir().unwrap();
        fs::create_dir(repo.path().join(".git")).unwrap();
        prepare_worktree_folder(repo.path());
        assert!(repo.path().join(".fleetify-worktrees").is_dir());
        assert_eq!(paths(repo.path(), &none()), [".fleetify-worktrees", ".git"]);

        let plain = tempfile::tempdir().unwrap();
        prepare_worktree_folder(plain.path());
        assert!(!plain.path().join(".fleetify-worktrees").exists());

        let wt = tempfile::tempdir().unwrap();
        write(&wt.path().join(".git"), "gitdir: /elsewhere\n");
        prepare_worktree_folder(wt.path());
        assert!(!wt.path().join(".fleetify-worktrees").exists());
    }

    /// A `.git` that is a link leading outside the workspace isn't mounted:
    /// Docker would follow it and mount that host folder inside the
    /// container. A note says so without naming where it leads.
    #[cfg(unix)]
    #[test]
    fn a_git_link_leading_outside_is_not_mounted() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir(outside.path().join("secrets")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secrets"), dir.path().join(".git"))
            .unwrap();
        let plan = readonly_paths(dir.path(), &none());
        assert!(plan.paths.is_empty(), "{:?}", plan.paths);
        assert_eq!(plan.notes.len(), 1, "{:?}", plan.notes);
        assert!(plan.notes[0].contains("`.git`"), "{:?}", plan.notes);
        assert!(
            !plan.notes[0].contains("secrets"),
            "names the target: {:?}",
            plan.notes
        );
        let outside_str = outside.path().to_string_lossy().into_owned();
        assert!(!plan.notes[0].contains(&outside_str), "{:?}", plan.notes);
    }

    /// A `.git` link that resolves inside the workspace mounts what it
    /// resolves to, not the link's own name.
    #[cfg(unix)]
    #[test]
    fn a_git_link_inside_mounts_its_resolved_target() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".realgit")).unwrap();
        std::os::unix::fs::symlink(".realgit", dir.path().join(".git")).unwrap();
        let plan = readonly_paths(dir.path(), &none());
        assert_eq!(plan.paths, [".realgit"]);
        assert!(plan.notes.is_empty(), "{:?}", plan.notes);
    }

    /// Any listed path reached through a link that leads outside (Husky's
    /// folder linked elsewhere, say) is skipped the same way, with a note.
    #[cfg(unix)]
    #[test]
    fn a_listed_path_through_an_outside_link_is_skipped_with_a_note() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir_all(outside.path().join("_")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join(".husky")).unwrap();
        let facts = GitConfigFacts {
            hooks_path: Some(dir.path().join(".husky/_")),
            ..none()
        };
        let plan = readonly_paths(dir.path(), &facts);
        assert_eq!(plan.paths, [".git"]);
        assert_eq!(plan.notes.len(), 1, "{:?}", plan.notes);
        assert!(plan.notes[0].contains("`.husky/_`"), "{:?}", plan.notes);
    }

    /// A `-v` mount can't carry a `:` in a path, so such a path is skipped
    /// with a note and the container still starts.
    #[test]
    fn a_listed_path_with_a_colon_is_skipped_with_a_note() {
        if cfg!(windows) {
            return; // not a legal file name there
        }
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::create_dir_all(dir.path().join("we:ird/_")).unwrap();
        let facts = GitConfigFacts {
            hooks_path: Some(dir.path().join("we:ird/_")),
            ..none()
        };
        let plan = readonly_paths(dir.path(), &facts);
        assert_eq!(plan.paths, [".git"]);
        assert_eq!(plan.notes.len(), 1, "{:?}", plan.notes);
        assert!(plan.notes[0].contains("we:ird/_"), "{:?}", plan.notes);
    }

    #[test]
    fn config_paths_resolve_against_their_base() {
        let base = Path::new("/home/me/repo");
        assert_eq!(
            resolve_config_path(".husky/_", base),
            Path::new("/home/me/repo/.husky/_")
        );
        let abs = if cfg!(windows) {
            r"C:\hooks"
        } else {
            "/opt/hooks"
        };
        assert_eq!(resolve_config_path(abs, base), Path::new(abs));
    }

    #[test]
    fn config_origins_are_read_from_the_nul_separated_listing() {
        let cwd = Path::new("/home/me/repo");
        let out = "file:.git/config\0core.bare\0\
                   file:/home/me/.gitconfig\0user.name\0\
                   file:.git/../.gitconfig\0core.hookspath\0\
                   command line:\0x.y\0\
                   file:.git/config\0core.filemode\0";
        assert_eq!(
            config_origin_files(out, cwd),
            [
                cwd.join(".git/config"),
                PathBuf::from("/home/me/.gitconfig"),
                cwd.join(".git/../.gitconfig"),
            ]
        );
    }

    /// The canonical form is what the listing compares; a temp dir may sit
    /// behind a symlink (macOS `/var` → `/private/var`).
    #[test]
    fn a_workdir_behind_a_symlink_still_resolves() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::create_dir_all(dir.path().join(".husky/_")).unwrap();
        let facts = GitConfigFacts {
            hooks_path: Some(canon(dir.path()).join(".husky/_")),
            ..none()
        };
        assert_eq!(paths(dir.path(), &facts), [".git", ".husky/_"]);
    }
}
