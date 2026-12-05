use super::*;

fn spec() -> RunSpec {
    RunSpec {
        image: ContainerImage::parse("node:22").unwrap(),
        host_workdir: "/home/me/repo/.claude/worktrees/feat-x".into(),
        readonly_paths: vec![],
        add_host_gateway: true,
        name: "fleetify-abc123".into(),
    }
}

/// The mount is what makes docker-run orthogonal to Git: the container
/// works on the HOST checkout (the worktree when there is one), so host
/// git keeps working and the agent's edits land in the real repository.
#[test]
fn run_argv_mounts_the_session_workdir_at_a_stable_path() {
    let argv = run_argv(&spec());
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "-v" && w[1] == "/home/me/repo/.claude/worktrees/feat-x:/workspace"),
        "{argv:?}"
    );
    assert!(
        argv.windows(2).any(|w| w == ["-w", "/workspace"]),
        "{argv:?}"
    );
}

/// The project's `.git` goes in read-only, on top of the read-write
/// workspace. Git on the host runs the commands `.git`'s config and
/// hooks name, and a worktree's `.git` file says where its repository
/// is, so the container must not be able to change either.
#[test]
fn run_argv_mounts_the_projects_git_read_only_over_the_workspace() {
    let mut s = spec();
    s.readonly_paths = vec![".git".into()];
    let argv = run_argv(&s);
    let git = std::path::Path::new(&s.host_workdir).join(".git");
    let want = format!("{}:/workspace/.git:ro", git.to_string_lossy());
    let git_at = argv
        .windows(2)
        .position(|w| w[0] == "-v" && w[1] == want)
        .unwrap_or_else(|| panic!("no read-only .git mount: {argv:?}"));
    let ws_at = argv
        .windows(2)
        .position(|w| w[0] == "-v" && w[1].ends_with(":/workspace"))
        .unwrap();
    assert!(ws_at < git_at, "{argv:?}");
    let image_at = argv.iter().position(|a| a == "node:22").unwrap();
    assert!(git_at < image_at, "{argv:?}");
}

#[test]
fn a_workdir_without_git_gets_no_git_mount() {
    let argv = run_argv(&spec());
    assert!(
        !argv.iter().any(|a| a.contains("/workspace/.git")),
        "{argv:?}"
    );
}

/// Every read-only path goes on top of the workspace at the same place
/// under `/workspace`: Husky's hooks folder, say, next to `.git`.
#[test]
fn run_argv_mounts_each_readonly_path_over_the_workspace() {
    let mut s = spec();
    s.readonly_paths = vec![".git".into(), ".husky/_".into(), "libs/a/.git".into()];
    let argv = run_argv(&s);
    let host = |rel: &str| {
        rel.split('/')
            .fold(std::path::PathBuf::from(&s.host_workdir), |p, c| p.join(c))
            .to_string_lossy()
            .into_owned()
    };
    for rel in [".git", ".husky/_", "libs/a/.git"] {
        let want = format!("{}:/workspace/{rel}:ro", host(rel));
        assert!(
            argv.windows(2).any(|w| w[0] == "-v" && w[1] == want),
            "no read-only mount for {rel}: {argv:?}"
        );
    }
}

/// Detached and kept alive via an ENTRYPOINT OVERRIDE, not a trailing
/// command. A trailing `sleep infinity` is passed as arguments to any
/// entrypoint the image defines — verified live on an ENTRYPOINT image:
/// the container exited instantly and the first exec found it dead.
#[test]
fn run_argv_detaches_and_keeps_the_container_alive() {
    let argv = run_argv(&spec());
    assert!(argv.contains(&"-d".to_string()), "{argv:?}");
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "--entrypoint" && w[1] == "sleep"),
        "the entrypoint must be overridden, or service images die at start: {argv:?}"
    );
    assert_eq!(argv.last().unwrap(), "infinity");
    // And the image comes right before its single argument.
    let image_at = argv.iter().position(|a| a == "node:22").unwrap();
    assert_eq!(image_at + 2, argv.len());
}

/// `--` ends docker's options right before the image, so the image is
/// never read as one, whatever it is called.
#[test]
fn run_argv_ends_the_options_before_the_image() {
    let argv = run_argv(&spec());
    let image_at = argv.iter().position(|a| a == "node:22").unwrap();
    assert_eq!(argv[image_at - 1], "--", "{argv:?}");
    assert_eq!(
        argv.iter().filter(|a| *a == "--").count(),
        1,
        "only one end-of-options marker: {argv:?}"
    );
}

/// Linux does not resolve host.docker.internal without this, so a
/// loopback-rewritten base URL would point at nothing.
#[test]
fn run_argv_maps_the_host_gateway_when_asked() {
    let argv = run_argv(&spec());
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "--add-host" && w[1] == "host.docker.internal:host-gateway"),
        "{argv:?}"
    );
    let mut no_gw = spec();
    no_gw.add_host_gateway = false;
    assert!(!run_argv(&no_gw).iter().any(|a| a == "--add-host"));
}

/// The image is the last thing before the command, and every flag
/// precedes it — anything after the image is an argument to the
/// container's command, not to docker.
#[test]
fn every_flag_precedes_the_image() {
    let mut s = spec();
    s.readonly_paths = vec![".git".into()];
    let argv = run_argv(&s);
    let image_at = argv.iter().position(|a| a == "node:22").unwrap();
    for flag in ["-v", "--add-host", "-w", "--name", "-d", "--entrypoint"] {
        if let Some(at) = argv.iter().rposition(|a| a == flag) {
            assert!(at < image_at, "{flag} must precede the image: {argv:?}");
        }
    }
}

/// The workspace and its `.git` are the only mounts. Sign-in files are
/// copied in instead (`credential_copy_argv`): a mounted credential
/// folder would let the container rewrite the settings, hooks and MCP
/// config the CLI on this machine runs commands from.
#[test]
fn run_argv_mounts_nothing_but_the_workspace_and_its_git() {
    let mut s = spec();
    s.readonly_paths = vec![".git".into()];
    let argv = run_argv(&s);
    let mounts: Vec<&String> = argv
        .windows(2)
        .filter(|w| w[0] == "-v" || w[0] == "--mount")
        .map(|w| &w[1])
        .collect();
    assert_eq!(mounts.len(), 2, "{mounts:?}");
    assert!(mounts[0].ends_with(":/workspace"), "{mounts:?}");
    assert!(mounts[1].ends_with(":/workspace/.git:ro"), "{mounts:?}");
}

/// A sign-in file goes in over stdin, as the container's own user, into
/// that user's home. Its contents never ride the argv, and its path
/// rides positional arguments rather than the script text.
#[test]
fn credential_copy_argv_pipes_the_file_into_the_containers_home() {
    let argv = credential_copy_argv("c1", ".kimi-code/credentials/kimi-code.json");
    assert_eq!(&argv[..4], ["docker", "exec", "-i", "c1"], "{argv:?}");
    assert_eq!(
        &argv[4..],
        [
            "sh",
            "-c",
            CREDENTIAL_COPY_SCRIPT,
            "sh",
            ".kimi-code/credentials",
            "kimi-code.json",
            WORKSPACE_MOUNT,
        ],
        "{argv:?}"
    );
    assert!(!CREDENTIAL_COPY_SCRIPT.contains("kimi"));
    // No `-u`: the file must belong to the user the agent runs as.
    assert!(!argv.iter().any(|a| a == "-u" || a == "--user"), "{argv:?}");
}

/// Run the copy script with a real `sh`: `$HOME` and the workspace path
/// stand in for the container's, `input` is the file. Whether it
/// succeeded.
#[cfg(unix)]
fn run_copy_script(
    home: &std::path::Path,
    workspace: &std::path::Path,
    target: &str,
    input: &[u8],
) -> bool {
    run_copy_script_in(Some(home.as_os_str()), workspace, workspace, target, input).0
}

/// The copy script with `$HOME` set to `home` (unset when `None`), run
/// from `cwd`. Whether it succeeded, and what it said on stderr.
#[cfg(unix)]
fn run_copy_script_in(
    home: Option<&std::ffi::OsStr>,
    workspace: &std::path::Path,
    cwd: &std::path::Path,
    target: &str,
    input: &[u8],
) -> (bool, String) {
    use std::io::Write;
    let mut argv = credential_copy_argv("c1", target);
    *argv.last_mut().unwrap() = workspace.to_string_lossy().into_owned();
    let mut cmd = fleetify_core::process::command("sh");
    cmd.args(&argv[5..])
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    match home {
        Some(home) => cmd.env("HOME", home),
        None => cmd.env_remove("HOME"),
    };
    let mut child = cmd.spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input);
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// An unset `$HOME` is refused, saying so.
#[cfg(unix)]
#[test]
fn the_credential_copy_script_says_when_home_is_unset() {
    let workspace = tempfile::tempdir().unwrap();
    let (ok, err) = run_copy_script_in(
        None,
        workspace.path(),
        workspace.path(),
        ".codex/auth.json",
        b"t",
    );
    assert!(!ok);
    assert!(err.contains("HOME isn't set"), "{err}");
    let (ok, err) = run_copy_script_in(
        Some(std::ffi::OsStr::new("")),
        workspace.path(),
        workspace.path(),
        ".codex/auth.json",
        b"t",
    );
    assert!(!ok);
    assert!(err.contains("HOME isn't set"), "{err}");
}

/// A relative `$HOME` would land under the exec's working folder, the
/// workspace, so it is refused and nothing is made.
#[cfg(unix)]
#[test]
fn the_credential_copy_script_refuses_a_relative_home() {
    let workspace = tempfile::tempdir().unwrap();
    let (ok, err) = run_copy_script_in(
        Some(std::ffi::OsStr::new("rel")),
        workspace.path(),
        workspace.path(),
        ".codex/auth.json",
        b"t",
    );
    assert!(!ok);
    assert!(err.contains("absolute"), "{err}");
    assert!(!workspace.path().join("rel").exists());
}

/// A `$HOME` that doesn't exist yet is made, as before, and the copy
/// lands there; but not one that would sit inside the workspace.
#[cfg(unix)]
#[test]
fn the_credential_copy_script_makes_a_missing_home_outside_the_workspace_only() {
    let workspace = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("users/agent");
    assert!(run_copy_script(
        &home,
        workspace.path(),
        ".codex/auth.json",
        b"t"
    ));
    assert_eq!(
        std::fs::read_to_string(home.join(".codex/auth.json")).unwrap(),
        "t"
    );

    let inside = workspace.path().join("users/agent");
    let (ok, err) = run_copy_script_in(
        Some(inside.as_os_str()),
        workspace.path(),
        base.path(),
        ".codex/auth.json",
        b"t",
    );
    assert!(!ok);
    assert!(err.contains("inside the workspace"), "{err}");
    assert!(!workspace.path().join("users").exists());
}

/// The script writes its stdin to the named file, readable by the owner
/// alone, creating the folders on the way.
#[cfg(unix)]
#[test]
fn the_credential_copy_script_writes_stdin_to_a_private_file() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    assert!(run_copy_script(
        home.path(),
        workspace.path(),
        ".kimi-code/credentials/kimi-code.json",
        br#"{"access_token":"t"}"#,
    ));
    let file = home.path().join(".kimi-code/credentials/kimi-code.json");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        r#"{"access_token":"t"}"#
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    let dir = std::fs::metadata(file.parent().unwrap()).unwrap();
    assert_eq!(dir.permissions().mode() & 0o077, 0, "folder open to others");
}

/// An image whose `$HOME` is inside the workspace would put the copy in
/// the user's project, on the host. The script refuses, and so it does
/// when the target folder resolves there through a link.
#[cfg(unix)]
#[test]
fn the_credential_copy_script_refuses_a_home_inside_the_workspace() {
    let workspace = tempfile::tempdir().unwrap();
    let home = workspace.path().join("home");
    std::fs::create_dir(&home).unwrap();
    assert!(!run_copy_script(
        &home,
        workspace.path(),
        ".codex/auth.json",
        b"t"
    ));
    assert!(!home.join(".codex/auth.json").exists());

    let home = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(workspace.path(), home.path().join(".codex")).unwrap();
    assert!(!run_copy_script(
        home.path(),
        workspace.path(),
        ".codex/auth.json",
        b"t"
    ));
    assert!(!workspace.path().join("auth.json").exists());
}

/// A link already sitting at the target is replaced, not written
/// through: whatever it pointed at stays as it was.
#[cfg(unix)]
#[test]
fn the_credential_copy_script_replaces_a_link_at_the_target() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let victim = elsewhere.path().join("victim");
    std::fs::write(&victim, "keep").unwrap();
    std::fs::create_dir(home.path().join(".codex")).unwrap();
    let target = home.path().join(".codex/auth.json");
    std::os::unix::fs::symlink(&victim, &target).unwrap();

    assert!(run_copy_script(
        home.path(),
        workspace.path(),
        ".codex/auth.json",
        b"new"
    ));
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    assert!(!std::fs::symlink_metadata(&target)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
    let mode = std::fs::metadata(&target).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
}

/// A file that sits right in the home folder needs no folder made.
#[test]
fn credential_copy_argv_handles_a_file_in_the_home_itself() {
    let argv = credential_copy_argv("c1", ".netrc");
    assert_eq!(
        &argv[argv.len() - 3..argv.len() - 1],
        ["", ".netrc"],
        "{argv:?}"
    );
}

/// `--` ends docker's options before every user-chosen value: the image
/// in `pull` and `image inspect`, the service in `compose ps`.
#[test]
fn pull_inspect_and_compose_ps_end_the_options_before_the_value() {
    let image = ContainerImage::parse("node:22").unwrap();
    assert_eq!(pull_argv(&image), ["pull", "--", "node:22"]);
    assert_eq!(
        image_inspect_argv(&image),
        ["image", "inspect", "--", "node:22"]
    );
    let service = ComposeService::parse("web").unwrap();
    let ps = compose_ps_argv(std::path::Path::new("/p/compose.yml"), &service);
    assert_eq!(&ps[ps.len() - 2..], ["--", "web"], "{ps:?}");
    assert_eq!(&ps[..3], ["compose", "-f", "/p/compose.yml"], "{ps:?}");
}

/// The stored id reaches `docker start` as an argument, and PATCH can
/// write it. One docker wouldn't accept as a name is not reused.
#[test]
fn only_a_valid_stored_container_id_is_reused() {
    assert_eq!(reusable_container_id(Some("abc123")), Some("abc123"));
    assert_eq!(
        reusable_container_id(Some("fleetify-abc.1_x")),
        Some("fleetify-abc.1_x")
    );
    for bad in ["", "-x", "--privileged", "a b", "a;b"] {
        assert_eq!(reusable_container_id(Some(bad)), None, "{bad:?}");
    }
    assert_eq!(reusable_container_id(None), None);
}

/// A row written before the image check existed is checked again where
/// provisioning uses it, before any docker command runs.
#[tokio::test]
async fn ensure_ready_refuses_a_stored_bad_image_before_docker() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,exec_mode,\
             container_source,container_image) \
             VALUES ('s1','t','claude-code','claude-code','2026-12-01T00:00:00Z',\
             'docker-run','image','--privileged')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let session = sqlx::query_as::<_, crate::models::session::Session>(
        "SELECT * FROM sessions WHERE id = 's1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(session.container_id.is_none());
    let dir = tempfile::tempdir().unwrap();
    let err = ensure_ready(&pool, &session, &dir.path().to_string_lossy(), None)
        .await
        .expect_err("a bad stored image must be refused");
    let msg = err.to_string();
    assert!(
        msg.contains("--privileged") && msg.contains("image"),
        "{msg}"
    );
}

/// Killing the host docker client leaves the agent running (docker exec
/// does not propagate client death): the kill has to happen inside.
#[test]
fn abort_kills_the_sessions_processes_inside_the_container() {
    let argv = kill_in_container_argv("c1", "3f2a-sess");
    assert_eq!(&argv[..3], &["docker", "exec", "c1"]);
    let script = argv.last().unwrap();
    assert!(script.contains("FLEETIFY_SESSION_ID=3f2a-sess"), "{script}");
    assert!(script.contains("kill -TERM"), "{script}");
    assert!(
        script.ends_with("true"),
        "a finished turn is not a failure: {script}"
    );
}

/// Regression: `pkill -f "[c]laude"` killed every process whose command
/// line mentioned claude: other sessions' turns in the same container,
/// the user's own `claude`, an editor on `.claude/settings.json`.
#[test]
fn abort_no_longer_matches_processes_by_name() {
    let script = kill_in_container_argv("c1", "s1").pop().unwrap();
    assert!(!script.contains("pkill"), "{script}");
    assert!(!script.contains("laude"), "{script}");
}

#[test]
fn only_plain_session_ids_reach_the_kill_script() {
    assert!(is_plain_session_id("2b7c0e9a-1d4f-4c5e-9a8b-0c1d2e3f4a5b"));
    for bad in ["", "x'; reboot; '", "a b", "$(id)"] {
        assert!(!is_plain_session_id(bad), "{bad:?}");
    }
}

/// The script, run by a real `sh`, kills a process tagged with the
/// session and spares one tagged with another session.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_kill_script_stops_only_the_tagged_session() {
    let spawn_tagged = |sid: &str| {
        fleetify_core::process::command("sleep")
            .arg("30")
            .env("FLEETIFY_SESSION_ID", sid)
            .spawn()
            .unwrap()
    };
    let mut mine = spawn_tagged("sess-mine");
    let mut other = spawn_tagged("sess-other");
    let script = kill_in_container_argv("c1", "sess-mine").pop().unwrap();
    let ok = fleetify_core::process::command("sh")
        .args(["-c", &script])
        .env_remove("FLEETIFY_SESSION_ID")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let mut stopped = false;
    for _ in 0..50 {
        if mine.try_wait().unwrap().is_some() {
            stopped = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(stopped, "the tagged session's process was not stopped");
    assert!(
        other.try_wait().unwrap().is_none(),
        "another session's process was killed"
    );
    let _ = other.kill();
    let _ = other.wait();
}

#[test]
fn container_names_are_deterministic_and_prefixed() {
    let a = container_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789");
    assert_eq!(
        a,
        container_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789")
    );
    assert!(a.starts_with("fleetify-"));
    // Docker names allow [a-zA-Z0-9][a-zA-Z0-9_.-]*; the hyphens in a
    // uuid are stripped so the tail can never start one.
    assert!(a
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'));
}
