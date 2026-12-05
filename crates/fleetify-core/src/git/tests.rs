#[cfg(feature = "tokio")]
use super::overrides::non_utf8_repo_key;
#[cfg(feature = "tokio")]
use super::push::{hardened_receive_pack, is_local_url, push_target};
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
