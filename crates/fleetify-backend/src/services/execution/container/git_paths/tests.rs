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
/// outside the workspace, or the workspace itself, is not listed.
/// Mounting the workspace read-only would stop the agent.
#[test]
fn hooks_folders_outside_covered_or_the_root_are_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".git/hooks")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    for hooks in [
        dir.path().join(".git/hooks"),
        outside.path().to_path_buf(),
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
    let facts = GitConfigFacts {
        submodule_git_files: ["libs/a", "vendor/b c", "libs/nogit", "../escape"]
            .iter()
            .map(|p| join_rel(root, p).join(".git"))
            .collect(),
        ..none()
    };
    assert_eq!(
        paths(root, &facts),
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
    prepare(repo.path(), &none());
    assert!(repo.path().join(".fleetify-worktrees").is_dir());
    assert_eq!(paths(repo.path(), &none()), [".fleetify-worktrees", ".git"]);

    let plain = tempfile::tempdir().unwrap();
    prepare(plain.path(), &none());
    assert!(!plain.path().join(".fleetify-worktrees").exists());

    let wt = tempfile::tempdir().unwrap();
    write(&wt.path().join(".git"), "gitdir: /elsewhere\n");
    prepare(wt.path(), &none());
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
    std::os::unix::fs::symlink(outside.path().join("secrets"), dir.path().join(".git")).unwrap();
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

/// A hooks folder that doesn't exist yet is made on the host first, so it
/// goes in read-only and the container can't create it with hooks of its
/// own. Never through a link: nothing is made outside the project.
#[test]
fn a_missing_hooks_folder_is_made_and_listed() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let facts = GitConfigFacts {
        hooks_path: Some(dir.path().join(".husky/_")),
        ..none()
    };
    prepare(dir.path(), &facts);
    assert!(dir.path().join(".husky/_").is_dir());
    let plan = readonly_paths(dir.path(), &facts);
    assert!(
        plan.paths.iter().any(|p| p == ".husky/_"),
        "{:?}",
        plan.paths
    );
    assert!(plan.notes.is_empty(), "{:?}", plan.notes);
}

#[cfg(unix)]
#[test]
fn nothing_is_made_through_a_link_that_leads_outside() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join(".husky")).unwrap();
    let facts = GitConfigFacts {
        hooks_path: Some(dir.path().join(".husky/_")),
        include_files: vec![dir.path().join(".husky/extra.inc")],
        ..none()
    };
    prepare(dir.path(), &facts);
    assert!(!outside.path().join("_").exists());
    assert!(!outside.path().join("extra.inc").exists());
    let plan = readonly_paths(dir.path(), &facts);
    assert_eq!(plan.paths, [".fleetify-worktrees", ".git"]);
    assert_eq!(plan.notes.len(), 2, "{:?}", plan.notes);
}

/// A hooks folder or include file that should be read-only and isn't
/// there (it couldn't be made) gets a note.
#[test]
fn a_missing_hooks_folder_or_include_file_gets_a_note() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let facts = GitConfigFacts {
        hooks_path: Some(dir.path().join("hooks")),
        include_files: vec![dir.path().join("local.inc")],
        ..none()
    };
    let plan = readonly_paths(dir.path(), &facts);
    assert_eq!(plan.paths, [".git"]);
    assert_eq!(plan.notes.len(), 2, "{:?}", plan.notes);
    assert!(
        plan.notes.iter().any(|n| n.contains("`hooks`")),
        "{:?}",
        plan.notes
    );
    assert!(
        plan.notes.iter().any(|n| n.contains("`local.inc`")),
        "{:?}",
        plan.notes
    );
}

/// Every file an include directive names goes in, active or not, there
/// or not: a missing one gets an empty placeholder, kept out of `git
/// status` and `git add -A` through `.git/info/exclude`.
#[test]
fn include_files_are_listed_even_when_missing_or_inactive() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join(".git")).unwrap();
    write(&root.join("cfg/inactive.inc"), "[core]\n");
    let facts = GitConfigFacts {
        include_files: vec![root.join(".gitconfig.local"), root.join("cfg/inactive.inc")],
        ..none()
    };
    prepare(root, &facts);
    assert_eq!(
        fs::read_to_string(root.join(".gitconfig.local")).unwrap(),
        ""
    );
    let exclude = fs::read_to_string(root.join(".git/info/exclude")).unwrap();
    assert!(
        exclude.lines().any(|l| l == "/.gitconfig.local"),
        "{exclude}"
    );
    // An existing file is left as it is, and not excluded.
    assert_eq!(
        fs::read_to_string(root.join("cfg/inactive.inc")).unwrap(),
        "[core]\n"
    );
    assert!(!exclude.contains("inactive.inc"), "{exclude}");
    // Running again adds nothing twice.
    prepare(root, &facts);
    let again = fs::read_to_string(root.join(".git/info/exclude")).unwrap();
    assert_eq!(again.matches("/.gitconfig.local").count(), 1, "{again}");

    let plan = readonly_paths(root, &facts);
    assert_eq!(
        plan.paths,
        [
            ".fleetify-worktrees",
            ".git",
            ".gitconfig.local",
            "cfg/inactive.inc"
        ]
    );
}

/// `git config -z --show-origin --get-regexp` gives `file:<origin>`, then
/// `<key>\n<value>`. A relative value is relative to the file that holds
/// it; a relative origin, to the top of the checkout.
#[test]
fn include_directives_resolve_against_the_file_that_holds_them() {
    let base = Path::new("/r");
    let out = "file:.git/config\0include.path\n../.gitconfig\0\
                   file:/home/me/.gitconfig\0includeif.gitdir:/x/.path\ninc/a\0\
                   file:/home/me/.gitconfig\0include.path\n/abs/b\0\
                   command line:\0include.path\nz\0";
    assert_eq!(
        include_files(out, base),
        [
            PathBuf::from("/r/.git/../.gitconfig"),
            PathBuf::from("/home/me/inc/a"),
            PathBuf::from("/abs/b"),
        ]
    );
}

/// `git config -z -f .gitmodules --get-regexp` gives `<key>\n<path>`.
#[test]
fn submodule_paths_come_from_gits_own_reading() {
    let top = Path::new("/r");
    let out = "submodule.a.b.path\nlibs/a\0submodule.c.path\nv/c d\0";
    assert_eq!(
        submodule_git_files(out, top),
        [
            PathBuf::from("/r/libs/a/.git"),
            PathBuf::from("/r/v/c d/.git")
        ]
    );
}

/// The host-side reads drop what would point git elsewhere.
#[test]
fn inherited_git_variables_that_redirect_config_are_dropped() {
    let names = [
        "PATH",
        "HOME",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_PARAMETERS",
        "GIT_AUTHOR_NAME",
    ];
    let dropped: Vec<String> = git_env_to_drop(names.iter().map(std::ffi::OsString::from))
        .into_iter()
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    for name in &names[2..12] {
        assert!(
            dropped.iter().any(|d| d == name),
            "{name} kept: {dropped:?}"
        );
    }
    for kept in ["PATH", "HOME", "GIT_AUTHOR_NAME"] {
        assert!(!dropped.iter().any(|d| d == kept), "{kept} dropped");
    }
}

/// Against the real git, from a subfolder of the checkout: origins are
/// relative to the top, every include directive is listed (an inactive
/// one too), and `.gitmodules` is read the way git reads it, keys in any
/// case.
#[tokio::test]
async fn facts_come_from_git_relative_to_the_top_of_the_checkout() {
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
    git(&["config", "include.path", "../.gitconfig"]);
    git(&[
        "config",
        "includeIf.gitdir:/nowhere/.path",
        "../.inactive.inc",
    ]);
    write(
        &root.join(".gitmodules"),
        "[submodule \"a\"]\n\tPATH = libs/a\n",
    );
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();

    // Exists, so it can be compared in its canonical form on every OS.
    fs::create_dir_all(root.join("libs/a")).unwrap();

    let facts = read_config_facts(&sub).await;
    let top = canon(root);
    let git_config = canon(&root.join(".git/config"));
    assert!(
        facts
            .config_files
            .iter()
            .any(|f| fs::canonicalize(f).ok().as_ref() == Some(&git_config)),
        "{:?}",
        facts.config_files
    );
    // The include targets don't exist; their folder does.
    let in_top = |f: &PathBuf, name: &str| {
        let f = lexical(f);
        f.file_name().is_some_and(|n| n == name)
            && f.parent().and_then(|p| fs::canonicalize(p).ok()).as_ref() == Some(&top)
    };
    for name in [".gitconfig", ".inactive.inc"] {
        assert!(
            facts.include_files.iter().any(|f| in_top(f, name)),
            "{name}: {:?}",
            facts.include_files
        );
    }
    let submodule = canon(&root.join("libs/a"));
    assert_eq!(
        facts.submodule_git_files.len(),
        1,
        "{:?}",
        facts.submodule_git_files
    );
    let file = lexical(&facts.submodule_git_files[0]);
    assert!(
        file.file_name().is_some_and(|n| n == ".git"),
        "{}",
        file.display()
    );
    assert_eq!(
        file.parent().and_then(|p| fs::canonicalize(p).ok()),
        Some(submodule)
    );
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

/// The workspace named by a short (8.3) name, resolved with the `\\?\`
/// prefix, and a path git reports as resolved but without the prefix: the
/// path is still found relative to the workspace.
#[cfg(windows)]
#[test]
fn a_git_path_matches_a_short_named_workdir_through_its_resolved_root() {
    let workdir = Path::new(r"C:\PROGRA~1\proj");
    let root = Path::new(r"\\?\C:\Program Files\proj");
    let rel = |p: &str| lexical_rel(workdir, root, Path::new(p));
    assert_eq!(
        rel(r"C:\Program Files\proj\.husky\_").as_deref(),
        Some(".husky/_")
    );
    assert_eq!(
        rel(r"C:\Program Files\proj\.git\..\cfg\extra").as_deref(),
        Some("cfg/extra")
    );
    assert_eq!(rel(r"C:\Program Files\proj").as_deref(), Some(""));
    assert_eq!(rel(r"C:\Program Files\other\x"), None);
    // The short name itself still matches as the workspace is named.
    assert_eq!(rel(r"C:\PROGRA~1\proj\.git").as_deref(), Some(".git"));
}
