use super::*;

/// A base branch from the renderer that git would take for an option
/// (`--output=<file>` writes a file) is refused before git sees it.
#[tokio::test]
async fn a_base_git_could_take_for_an_option_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("r");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "i",
        ],
    ] {
        let out = fleetify_core::git::trap::isolated(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
    }
    let evil = format!("--output={}", tmp.path().join("written").display());
    assert!(pr_summary_context(&repo, &evil).await.is_none());
    let r = review_diff(repo.to_string_lossy().into_owned(), Some(evil), None).await;
    assert_eq!(r["ok"], false, "{r}");
    let written: Vec<_> = std::fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("written"))
        .collect();
    assert!(written.is_empty(), "git wrote {written:?}");
}

async fn git_ok(args: &[&str], p: &Path) -> bool {
    git::run("git", args, p, Duration::from_secs(10)).await.0 == 0
}

async fn seed_repo(p: &Path) -> bool {
    if !git_ok(&["init", "-b", "main"], p).await {
        return false;
    }
    let _ = git_ok(&["config", "user.email", "t@x"], p).await;
    let _ = git_ok(&["config", "user.name", "T"], p).await;
    std::fs::write(
        p.join("app.js"),
        "export const a = 1;
",
    )
    .unwrap();
    git_ok(&["add", "-A"], p).await && git_ok(&["commit", "-m", "init"], p).await
}

/// Regression: the PR dialog calls this BEFORE anything commits, so on a
/// freshly carved branch `main...HEAD` is empty. Feeding the CLI an empty
/// diff didn't make it cheap — it went and read the repo instead, and the
/// call timed out ("claude timed out") every single time. The context must
/// fall back to the working tree so the model has something to summarise.
#[tokio::test]
async fn pr_summary_context_falls_back_to_the_working_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    if !seed_repo(&repo).await {
        return; // no usable git in this sandbox
    }
    // A carved branch with NO commits of its own, and an uncommitted edit.
    assert!(git_ok(&["checkout", "-b", "fleet/topic-abc12345"], &repo).await);
    std::fs::write(
        repo.join("app.js"),
        "export const a = 2;
",
    )
    .unwrap();

    let ctx = pr_summary_context(&repo, "main").await.expect("context");
    assert!(
        ctx.uncommitted,
        "should have flagged the working-tree fallback"
    );
    assert!(
        ctx.diff.contains("export const a = 2"),
        "working-tree diff missing from context: {:?}",
        ctx.diff
    );
    assert!(
        ctx.files.contains("app.js"),
        "files missing: {:?}",
        ctx.files
    );
}

/// The committed range still wins when the branch HAS commits — the
/// fallback must not shadow a real PR diff with unrelated local edits.
#[tokio::test]
async fn pr_summary_context_prefers_the_commit_range() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    if !seed_repo(&repo).await {
        return;
    }
    assert!(git_ok(&["checkout", "-b", "fleet/topic-abc12345"], &repo).await);
    std::fs::write(
        repo.join("app.js"),
        "export const a = 3;
",
    )
    .unwrap();
    assert!(git_ok(&["commit", "-am", "bump"], &repo).await);

    let ctx = pr_summary_context(&repo, "main").await.expect("context");
    assert!(!ctx.uncommitted, "committed range should be used as-is");
    assert!(ctx.diff.contains("export const a = 3"));
    assert!(!ctx.log.trim().is_empty(), "commit log should be populated");
}

/// The failure diagnosis sends `git remote -v` to the user's AI provider.
#[tokio::test]
async fn the_diagnosis_prompt_lists_remotes_without_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    if !seed_repo(&repo).await {
        return;
    }
    let origin = "https://u:t@github.com/o/r.git";
    assert!(git_ok(&["remote", "add", "origin", origin], &repo).await);

    assert_eq!(
        remotes_for_prompt(&repo).await.as_deref(),
        Some(
            "origin\thttps://github.com/o/r.git (fetch)\n\
                 origin\thttps://github.com/o/r.git (push)\n"
        )
    );
}

/// The failure diagnosis sends the error it is asked about to the user's
/// AI provider too, and git or gh output can quote a remote URL.
#[test]
fn the_diagnosis_prompt_carries_the_error_without_credentials() {
    assert_eq!(
        error_for_prompt(
            "fatal: unable to access 'https://u:t@github.com/o/r.git/': denied\n\
                 remote: https://token@github.com/o/r/pull/new/x"
        ),
        "fatal: unable to access 'https://github.com/o/r.git/': denied\n\
             remote: https://github.com/o/r/pull/new/x"
    );
}

/// Regression: Fleetify is Türkiye-first, so AI-written subjects are often
/// Turkish. Cutting at byte 72 landed inside a two-byte letter and
/// panicked, crashing "generate commit message" and "Create PR".
#[test]
fn commit_message_keeps_72_characters_of_a_turkish_subject() {
    let subject =
        "fix(git): uzun Türkçe commit başlığı kısaltılırken uygulama çökmesin güvenle kes";
    assert_eq!(subject.chars().count(), 80);
    assert!(
        !subject.is_char_boundary(72),
        "fixture must put byte 72 inside a letter"
    );

    let message = clean_commit_message(&format!("\n  `{subject}`  \nbody text\n"));

    assert_eq!(message.chars().count(), 72);
    assert_eq!(
        message,
        "fix(git): uzun Türkçe commit başlığı kısaltılırken uygulama çökmesin güv"
    );
}

/// Diffs carry whatever the user's files contain, Turkish comments
/// included, so the prompt budget must not cut through a letter either.
#[test]
fn diff_cap_never_splits_a_turkish_letter() {
    let diff = "+// çğış\n".repeat(3000); // 13 bytes a line, 39 000 in all
    assert!(
        !diff.is_char_boundary(30_000),
        "fixture must put byte 30 000 inside a letter"
    );

    let capped = cap_diff(diff.clone(), 30_000);

    let head = capped
        .strip_suffix("\n…[truncated]")
        .expect("cut is marked");
    // Backs off one byte, to the start of the ı that byte 30 000 is in.
    assert_eq!(head.len(), 29_999);
    assert!(diff.starts_with(head));
    assert_eq!(cap_diff("+kısa\n".to_string(), 30_000), "+kısa\n");
}

/// A stand-in CLI named `name`: it writes its process id to `pid`,
/// waits for the file `release`, and prints "ok".
#[cfg(unix)]
fn stand_in_cli(dir: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join(name);
    // It gives up after a minute, so a failed test never leaves it
    // running.
    let script = format!(
        "#!/bin/sh\n\
             echo $$ > '{dir}/pid.tmp' && mv '{dir}/pid.tmp' '{dir}/pid'\n\
             tries=0\n\
             while [ ! -e '{dir}/release' ] && [ $tries -lt 600 ]; do\n\
             sleep 0.1\n\
             tries=$((tries + 1))\n\
             done\n\
             echo ok\n",
        dir = dir.display()
    );
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// What a codex run adds to [`CODEX`]: the model and provider of the
/// user's own `config.toml` as `-c` overrides, then the file its last
/// message goes to. Against a `CODEX_HOME` of the test's own.
#[test]
fn a_codex_run_keeps_the_users_model_and_provider() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("config.toml"),
        "model = \"local-model\"\nmodel_provider = \"ollama\"\n",
    )
    .unwrap();
    let file = home.path().join("last-message.txt");

    assert_eq!(
        codex_extra_args(home.path(), &file).unwrap(),
        [
            "-c".to_string(),
            "model=\"local-model\"".to_string(),
            "-c".to_string(),
            "model_provider=\"ollama\"".to_string(),
            "--output-last-message".to_string(),
            file.to_string_lossy().into_owned(),
        ]
    );

    // A provider that can't be passed on fails the run.
    std::fs::write(
        home.path().join("config.toml"),
        "model = \"m\"\nmodel_provider = \"my.provider\"\n",
    )
    .unwrap();
    assert!(codex_extra_args(home.path(), &file).is_err());
}

/// A codex run writes its last message to the file named after
/// `--output-last-message`, and that is the answer, whatever else it
/// printed. The file is gone once the call returns. Against a stand-in
/// `codex` that writes one and prints something else.
#[cfg(unix)]
#[tokio::test]
async fn a_codex_run_answers_with_its_last_message() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("codex");
    std::fs::write(
        &bin,
        "#!/bin/sh\n\
             while [ $# -gt 0 ]; do\n\
             if [ \"$1\" = --output-last-message ]; then printf 'the answer\\n' > \"$2\"; fi\n\
             shift\n\
             done\n\
             echo 'progress, not the answer'\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let folder = tmp.path().join("helper");
    std::fs::create_dir(&folder).unwrap();

    let (ok, _, out, err) = spawn_session_cli(
        &folder,
        bin.to_str().unwrap(),
        CODEX.1,
        "hi",
        Duration::from_secs(30),
    )
    .await;

    assert!(ok, "{err}");
    assert_eq!(out, "the answer");
    assert_eq!(
        std::fs::read_dir(&folder).unwrap().count(),
        0,
        "the file stayed"
    );
}

/// Runs the stand-in through `spawn_session_cli` and says whether its
/// process was registered as Fleetify's own while it ran, and whether
/// it still is once the call has returned.
#[cfg(unix)]
async fn registered_while_and_after(name: &str) -> (bool, bool) {
    use fleetify_backend::services::cli_sessions::spawned;
    let tmp = tempfile::tempdir().unwrap();
    let bin = stand_in_cli(tmp.path(), name);
    let call = spawn_session_cli(
        tmp.path(),
        bin.to_str().unwrap(),
        &["--print"],
        "hi",
        Duration::from_secs(30),
    );
    let watch = async {
        // It gives up after 30 s, so a stand-in that never started
        // fails the test rather than hanging it.
        let mut pid = None;
        for _ in 0..1500 {
            if let Ok(text) = std::fs::read_to_string(tmp.path().join("pid")) {
                pid = Some(text.trim().parse::<u32>().unwrap());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = pid.expect("the stand-in CLI was never started");
        let while_running = spawned::is_spawned_pid(pid);
        std::fs::write(tmp.path().join("release"), "").unwrap();
        (pid, while_running)
    };
    let ((ok, _, out, err), (pid, while_running)) = tokio::join!(call, watch);
    assert!(ok, "{err}");
    assert_eq!(out, "ok");
    (while_running, spawned::is_spawned_pid(pid))
}

/// Claude Code lists a running `claude --print` like a session in a
/// terminal. The one behind a commit message or a review is Fleetify's
/// own process, and is registered as that for as long as it runs.
#[cfg(unix)]
#[tokio::test]
async fn a_claude_one_shot_is_registered_as_fleetifys_own_until_it_has_exited() {
    assert_eq!(registered_while_and_after("claude").await, (true, false));
}

/// The registry is for `claude` processes alone: no other CLI is ever
/// in a listing of Claude Code sessions.
#[cfg(unix)]
#[tokio::test]
async fn another_clis_one_shot_is_not_registered() {
    assert_eq!(registered_while_and_after("codex").await, (false, false));
}

/// The variables a command takes out of what its child inherits, besides
/// the internal secret, which every command Fleetify builds drops.
fn removed_env(cmd: &tokio::process::Command) -> Vec<String> {
    let mut removed: Vec<String> = cmd
        .as_std()
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(key, _)| key.to_string_lossy().into_owned())
        .filter(|key| key != fleetify_core::process::INTERNAL_SECRET_ENV)
        .collect();
    removed.sort();
    removed
}

/// R47: the app may itself run inside a Claude Code session, whose
/// environment says so. The `claude` behind a commit message or a
/// review inherits none of that, or its transcript would read as a
/// terminal session's, and get a row. Another CLI's environment stays
/// as it is.
#[test]
fn a_claude_one_shot_inherits_nothing_of_a_claude_code_session() {
    let folder = std::env::temp_dir();
    let mut expected: Vec<String> = fleetify_backend::services::cli_sessions::spawned::SESSION_ENV
        .iter()
        .map(|var| var.to_string())
        .collect();
    expected.sort();

    for bin in ["claude", "/usr/local/bin/claude"] {
        let cmd = session_cli_command(&folder, bin, &["--print"]);
        assert_eq!(removed_env(&cmd), expected, "{bin}");
    }
    let codex = session_cli_command(&folder, "codex", CODEX.1);
    assert!(removed_env(&codex).is_empty());
}

/// A helper CLI starts in the folder it is given: `run_session_cli`
/// gives it the user's private helper folder, and takes no repository
/// folder at all.
#[test]
fn a_helper_cli_starts_in_the_folder_it_is_given() {
    let folder = tempfile::tempdir().unwrap();
    for (bin, args) in [CLAUDE, CODEX] {
        let cmd = session_cli_command(folder.path(), bin, args);
        assert_eq!(cmd.as_std().get_current_dir(), Some(folder.path()), "{bin}");
        assert_eq!(
            cmd.as_std().get_args().collect::<Vec<_>>(),
            args.iter().map(std::ffi::OsStr::new).collect::<Vec<_>>(),
            "{bin}"
        );
    }
}

/// The helper CLIs load no project or shared-folder configuration.
/// Claude Code reads the user's own settings only, with no MCP server
/// and no tools.
/// Codex runs read-only, and outside any repository, as the folder it
/// starts in isn't one.
#[test]
fn the_helper_clis_load_no_project_configuration() {
    let (bin, args) = cli_for(Some("claude-code"));
    assert_eq!(bin, "claude");
    assert!(
        args.windows(2).any(|w| w == ["--setting-sources", "user"]),
        "{args:?}"
    );
    assert!(args.contains(&"--strict-mcp-config"), "{args:?}");
    assert!(
        !args.iter().any(|a| a.starts_with("--mcp-config")),
        "{args:?}"
    );
    assert!(args.windows(2).any(|w| w == ["--tools", ""]), "{args:?}");
    let denied = args
        .windows(2)
        .find(|w| w[0] == "--disallowedTools")
        .map(|w| w[1])
        .expect("--disallowedTools");
    for tool in ["Bash", "Edit", "Write", "WebFetch", "Read"] {
        assert!(denied.split(',').any(|t| t == tool), "{tool}: {denied}");
    }

    let (bin, args) = cli_for(Some("codex-cli"));
    assert_eq!(bin, "codex");
    assert_eq!(args.first(), Some(&"exec"), "{args:?}");
    assert!(
        args.windows(2).any(|w| w == ["--sandbox", "read-only"]),
        "{args:?}"
    );
    assert!(args.contains(&"--skip-git-repo-check"), "{args:?}");
    // No MCP server or other setting from the user's config.toml, no
    // session file, and no tool that runs a command or code.
    assert!(args.contains(&"--ignore-user-config"), "{args:?}");
    assert!(args.contains(&"--ephemeral"), "{args:?}");
    for feature in ["shell_tool", "unified_exec", "js_repl"] {
        let off = format!("features.{feature}=false");
        assert!(
            args.windows(2).any(|w| w[0] == "-c" && w[1] == off),
            "{feature}: {args:?}"
        );
    }
    // `codex exec` has no such flag: the run would stop at it.
    assert!(!args.contains(&"--quiet"), "{args:?}");
    assert!(
        args.windows(2)
            .any(|w| w[0] == "-c" && w[1] == "web_search=\"disabled\""),
        "{args:?}"
    );

    // A fallback runs the same command as when it is chosen.
    for (bin, args) in cli_fallback_chain("") {
        let chosen = if bin == "codex" {
            cli_for(Some("codex-cli"))
        } else {
            cli_for(Some("claude-code"))
        };
        assert_eq!((bin, args), chosen);
    }
}

#[test]
fn cli_for_picks_per_tool() {
    assert_eq!(cli_for(Some("claude-code")).0, "claude");
    assert_eq!(cli_for(Some("codex-cli")).0, "codex");
    // Unknown → claude (parity with Electron fallback).
    assert_eq!(cli_for(Some("does-not-exist")).0, "claude");
    assert_eq!(cli_for(None).0, "claude");
}

/// A repository with `origin` configured, on branch `feat/x`, whose
/// base branch is `main`, with git-lfs installed.
fn recovery_ctx() -> RecoveryContext {
    RecoveryContext {
        remotes: vec!["origin".into()],
        protected_branches: vec!["main".into()],
        current_branch: Some("feat/x".into()),
        lfs_installed: true,
        push_default: None,
        upstream_branch: Some("feat/x".into()),
        push_remote: Some("origin".into()),
        fetch_remote: Some("origin".into()),
        listed_remotes: vec!["origin".into()],
    }
}

/// A push, fetch or pull given no remote goes to the one git picks for
/// it, which must be a remote the repository has configured; one that
/// can't be told is refused.
#[test]
fn a_recovery_given_no_remote_uses_a_configured_one() {
    let refused =
        |ctx: &RecoveryContext, command: &str| vet_recovery_command(command, ctx).is_err();
    let ctx = RecoveryContext {
        remotes: vec!["origin".into(), "fork".into()],
        push_remote: Some("fork".into()),
        fetch_remote: Some("origin".into()),
        ..recovery_ctx()
    };
    for command in ["git push", "git push -u", "git fetch", "git pull --rebase"] {
        assert!(!refused(&ctx, command), "{command}");
    }

    let elsewhere = RecoveryContext {
        push_remote: Some("upstream".into()),
        fetch_remote: Some("upstream".into()),
        ..ctx.clone()
    };
    let untold = RecoveryContext {
        push_remote: None,
        fetch_remote: None,
        ..ctx.clone()
    };
    for ctx in [&elsewhere, &untold] {
        for command in ["git push", "git push -u", "git fetch", "git pull --rebase"] {
            assert!(refused(ctx, command), "{command} with {ctx:?}");
        }
        // A remote given is checked on its own.
        assert!(!refused(ctx, "git push origin HEAD"));
    }
}

/// `git fetch --all` fetches every remote `git remote` lists, so it runs
/// only when each of them has a URL.
#[test]
fn fetching_all_remotes_needs_each_to_have_a_url() {
    let ctx = recovery_ctx();
    assert!(vet_recovery_command("git fetch --all", &ctx).is_ok());
    let listed_without_a_url = RecoveryContext {
        listed_remotes: vec!["origin".into(), "vendor".into()],
        ..recovery_ctx()
    };
    assert!(vet_recovery_command("git fetch --all", &listed_without_a_url).is_err());
    assert!(vet_recovery_command("git fetch --prune --all", &listed_without_a_url).is_err());
}

/// A `custom-command` the diagnosis suggests runs only in a form the app
/// knows. Options that set configuration, a folder or a program for git
/// or gh to run are refused, and so are subcommands outside the list,
/// values that aren't plain remote or branch names, remotes the
/// repository doesn't have, scopes outside the short list, and control
/// characters, which the approval dialog wouldn't show.
#[test]
fn a_recovery_command_outside_the_known_forms_is_refused() {
    let ctx = recovery_ctx();
    for command in [
        "git -c \"alias.x=!sh -c id\" x",
        "git -c core.sshCommand=id fetch origin",
        "git -ccore.sshCommand=id fetch origin",
        "git fetch -c core.sshCommand=id origin",
        "git --config-env=core.sshCommand=X fetch",
        "git -C /tmp fetch",
        "git --exec-path=/tmp fetch",
        "git fetch --upload-pack=id origin",
        "git fetch --upload-pack id origin",
        "git push --receive-pack=id origin HEAD",
        "git --git-dir=/tmp/x fetch",
        // An abbreviation git would expand to --upload-pack.
        "git fetch --upl=id origin",
        "gh alias set x y",
        "gh extension install someone/x",
        "gh gist create x --public",
        "gh api /user",
        "git config core.fsmonitor id",
        "git rebase --exec id main",
        "git rebase -i main",
        "git rebase main",
        "git reset --hard",
        "git push --force origin HEAD",
        "git push origin +main",
        "git push origin :main",
        "git push https://example.com/x.git HEAD",
        "git push ../elsewhere HEAD",
        // Names of no remote the repository has configured.
        "git push upstream HEAD",
        "git fetch upstream",
        "git pull --rebase upstream main",
        "git fetch origin -- main",
        "git fetch --prune --prune",
        "git branch topic",
        "git branch -u",
        "gh repo set-default",
        "gh repo set-default a/b/c",
        "gh auth refresh -h -x",
        "gh auth refresh -s admin:org",
        "gh auth refresh --scopes=repo,delete_repo",
        "git fetch origin\nsh /tmp/a",
        "git fetch\torigin",
        "git fetch origin\u{7}",
        "git log | sh",
        "sh -c id",
        "",
    ] {
        assert!(
            vet_recovery_command(command, &ctx).is_err(),
            "{command:?} was accepted"
        );
    }
}

/// Only a remote with a URL counts: a section that sets other keys
/// alone, or an empty URL, configures none.
#[test]
fn only_remotes_with_a_url_count() {
    let config = "remote.origin.url https://github.com/o/r.git\n\
                      remote.fork.url git@github.com:me/r.git\n\
                      remote.my.mirror.url /srv/mirror.git\n\
                      remote.empty.url \n\
                      remote.origin.url https://github.com/o/r.git\n";
    assert_eq!(remotes_with_a_url(config), ["origin", "fork", "my.mirror"]);
    assert!(remotes_with_a_url("").is_empty());
}

/// `git lfs` runs only where git-lfs is installed: without it, git
/// would look for an alias of that name.
#[test]
fn the_lfs_recoveries_need_git_lfs() {
    let ctx = RecoveryContext {
        lfs_installed: false,
        ..recovery_ctx()
    };
    for command in ["git lfs install", "git lfs pull", "git lfs fetch"] {
        assert!(vet_recovery_command(command, &ctx).is_err(), "{command}");
        assert!(
            vet_recovery_command(command, &recovery_ctx()).is_ok(),
            "{command}"
        );
    }
}

/// The forms the app runs, with the risk it rates each at, and the
/// arguments it runs them with. A push to the base branch or to the
/// remote's default branch, a push whose branch can't be told, a request
/// for more scopes and a change to git's credential setup are high.
#[test]
fn the_known_recovery_commands_run_at_the_apps_rating() {
    use RecoveryRisk::{High, Low, Medium};
    let ctx = recovery_ctx();
    for (command, risk) in [
        ("git fetch origin", Low),
        ("git fetch --prune --all", Low),
        ("git pull --rebase origin main", Medium),
        ("git push -u origin HEAD", Medium),
        ("git push", Medium),
        ("git push origin fleet/topic-1:fleet/topic-1", Medium),
        ("git push --force-with-lease origin feat/x", High),
        ("git push origin main", High),
        ("git push origin HEAD:main", High),
        // The same branch, however the refspec names it.
        ("git push origin heads/main", High),
        ("git push origin refs/heads/main", High),
        ("git push origin HEAD:heads/main", High),
        ("git push origin HEAD:refs/heads/main", High),
        ("git push origin feat/x:refs/heads/feat/x", Medium),
        ("git rebase --abort", Medium),
        ("git merge --abort", Medium),
        ("git branch --set-upstream-to=origin/main", Low),
        ("git branch -u origin/main feat/x", Low),
        ("git lfs install", Medium),
        ("gh auth status", Low),
        ("gh auth refresh", Medium),
        ("gh auth refresh -h github.com -s workflow", High),
        (
            "gh auth refresh --hostname=github.com --scopes=repo,workflow,read:org",
            High,
        ),
        ("gh auth setup-git", High),
        ("gh repo set-default owner/repo.js", Low),
    ] {
        let vetted = vet_recovery_command(command, &ctx)
            .unwrap_or_else(|e| panic!("{command:?} was refused: {e}"));
        assert_eq!(vetted.risk, risk, "{command}");
        let mut tokens = command.split(' ');
        assert_eq!(Some(vetted.bin), tokens.next(), "{command}");
        assert_eq!(vetted.args, tokens.collect::<Vec<_>>(), "{command}");
    }

    // On the base branch, or with no branch checked out, a push of HEAD
    // is a push to the base branch, or to one that can't be told.
    for current in [Some("main".to_string()), None] {
        let ctx = RecoveryContext {
            current_branch: current.clone(),
            ..recovery_ctx()
        };
        for command in ["git push -u origin HEAD", "git push"] {
            let vetted = vet_recovery_command(command, &ctx).unwrap();
            assert_eq!(vetted.risk, High, "{command} on {current:?}");
        }
    }
}

/// A push with no refspec goes where `push.default` and the branch's
/// upstream send it. It is rated as a push of the checked-out branch
/// only when they show that is what it pushes, to a branch of the same
/// name; anything else is high.
#[test]
fn a_push_without_a_refspec_is_rated_by_where_it_goes() {
    use RecoveryRisk::{High, Medium};
    let ctx = |push_default: Option<&str>, upstream: Option<&str>| RecoveryContext {
        push_default: push_default.map(String::from),
        upstream_branch: upstream.map(String::from),
        ..recovery_ctx()
    };
    for (push_default, upstream, risk) in [
        // `simple`, git's default: the upstream, which must be of the
        // same name.
        (None, Some("feat/x"), Medium),
        (Some("simple"), Some("feat/x"), Medium),
        (None, None, High),
        (None, Some("feat/y"), High),
        // `current`: a branch of the same name.
        (Some("current"), None, Medium),
        // `upstream`: the upstream, whatever its name.
        (Some("upstream"), Some("feat/y"), Medium),
        (Some("upstream"), Some("main"), High),
        (Some("tracking"), None, High),
        // `matching` pushes every branch of the same name as one there.
        (Some("matching"), Some("feat/x"), High),
        (Some("nothing"), Some("feat/x"), High),
    ] {
        let ctx = ctx(push_default, upstream);
        for command in ["git push", "git push origin", "git push -u origin"] {
            let vetted = vet_recovery_command(command, &ctx).unwrap();
            assert_eq!(
                vetted.risk, risk,
                "{command} with push.default {push_default:?}, upstream {upstream:?}"
            );
        }
    }
}

/// The diagnosis' JSON for `action`, suggesting `command`, rated `risk`.
fn model_answer(action: &str, command: &str, risk: &str) -> String {
    serde_json::json!({
        "summary": "s", "action": action, "command": command,
        "risk": risk, "rationale": "r",
    })
    .to_string()
}

/// The approval dialog shows the risk the app rates the recovery at.
/// The model's own rating can raise it, never lower it.
#[test]
fn the_recovery_risk_is_the_apps_rating_or_higher() {
    let ctx = recovery_ctx();
    for (action, command, model, shown) in [
        ("force-with-lease", "", "low", "high"),
        ("pull-rebase", "", "low", "medium"),
        ("pull-rebase", "", "high", "high"),
        ("set-upstream", "", "bogus", "low"),
        (
            "custom-command",
            "git push --force-with-lease origin HEAD",
            "low",
            "high",
        ),
        ("manual", "", "low", "low"),
    ] {
        let diagnosis = diagnosis_from_output(
            &model_answer(action, command, model),
            "claude",
            "main",
            &ctx,
        );
        assert_eq!(diagnosis["action"], action, "{action}");
        assert_eq!(diagnosis["risk"], shown, "{action} {command} {model}");
    }
}

/// The dialog shows the command the app will run, as it will run it:
/// for a named action its own command, whatever the model wrote, and
/// for a custom command the arguments it vetted.
#[test]
fn the_diagnosis_shows_the_command_that_will_run() {
    let ctx = recovery_ctx();
    for (action, command, shown) in [
        (
            "pull-rebase",
            "git pull",
            "git pull --rebase --end-of-options origin main",
        ),
        (
            "force-with-lease",
            "git push --force",
            "git push --force-with-lease origin HEAD",
        ),
        ("set-upstream", "anything", "git push -u origin HEAD"),
        (
            "custom-command",
            "git  fetch \"origin\"",
            "git fetch origin",
        ),
    ] {
        let diagnosis = diagnosis_from_output(
            &model_answer(action, command, "low"),
            "claude",
            "main",
            &ctx,
        );
        assert_eq!(diagnosis["action"], action, "{action}");
        assert_eq!(diagnosis["command"], shown, "{action}");
    }
}

/// A suggested command outside the known forms falls back to "manual",
/// with no command to approve, and so does a named action when the
/// repository has no `origin`: git would take the name as a path.
#[test]
fn a_diagnosis_with_a_refused_command_falls_back_to_manual() {
    let ctx = recovery_ctx();
    for command in [
        "git -c alias.x=!id x",
        "git fetch origin\nsh /tmp/a",
        "gh extension install someone/x",
        "git push upstream HEAD",
    ] {
        let raw = model_answer("custom-command", command, "low");
        let diagnosis = diagnosis_from_output(&raw, "claude", "main", &ctx);
        assert_eq!(diagnosis["ok"], true, "{command}");
        assert_eq!(diagnosis["action"], "manual", "{command}");
        assert!(diagnosis["command"].is_null(), "{command}");
    }

    let no_origin = RecoveryContext {
        remotes: vec!["upstream".into()],
        ..recovery_ctx()
    };
    for action in ["pull-rebase", "force-with-lease", "set-upstream"] {
        let raw = model_answer(action, "", "low");
        let diagnosis = diagnosis_from_output(&raw, "claude", "main", &no_origin);
        assert_eq!(diagnosis["action"], "manual", "{action}");
        assert!(diagnosis["command"].is_null(), "{action}");
    }
    // A base that is no branch name falls back too.
    let raw = model_answer("pull-rebase", "", "low");
    let diagnosis = diagnosis_from_output(&raw, "claude", "--upload-pack=x", &ctx);
    assert_eq!(diagnosis["action"], "manual");
}

#[test]
fn shell_meta_detector_catches_compounds() {
    assert!(has_shell_meta("git status | grep foo"));
    assert!(has_shell_meta("git log; rm -rf /"));
    assert!(has_shell_meta("git rev-parse `whoami`"));
    assert!(has_shell_meta("git log $(echo HEAD)"));
    assert!(has_shell_meta("git log && rm"));
    assert!(has_shell_meta("git push --force-with-lease > out"));
    // Clean commands should pass.
    assert!(!has_shell_meta("git pull --rebase origin main"));
    assert!(!has_shell_meta("gh auth refresh"));
    assert!(!has_shell_meta("git rebase --abort"));
}

#[test]
fn tokenize_command_quoted_strings() {
    assert_eq!(
        tokenize_command("git commit -m \"fix: x\""),
        vec!["git", "commit", "-m", "fix: x"]
    );
    assert_eq!(
        tokenize_command("git commit -m 'literal $var stays'"),
        vec!["git", "commit", "-m", "literal $var stays"]
    );
    assert_eq!(
        tokenize_command("  gh   auth   refresh  "),
        vec!["gh", "auth", "refresh"]
    );
    assert_eq!(
        tokenize_command(r#"git config user.name "Doe, J.""#),
        vec!["git", "config", "user.name", "Doe, J."]
    );
    // Backslash escape inside double quotes.
    assert_eq!(
        tokenize_command(r#"echo "say \"hi\"""#),
        vec!["echo", "say \"hi\""]
    );
}
