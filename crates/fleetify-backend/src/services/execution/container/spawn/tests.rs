use super::*;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn container() -> ExecTarget {
    ExecTarget::Container {
        id: "c1".into(),
        workdir: "/work".into(),
    }
}

fn req<'a>(
    target: &'a ExecTarget,
    provider_id: &'a str,
    host_program: &'a str,
    args: &'a [String],
    envs: &'a [(String, String)],
) -> SpawnRequest<'a> {
    SpawnRequest {
        target,
        provider_id,
        host_program,
        args,
        envs,
        cwd: "",
        pipe_stdin: true,
    }
}

/// The whole point of Stage 1: an ACP bridge's long-lived stdin/stdout
/// JSON-RPC has to survive the docker wrapper. `docker exec -i` carries
/// it; claude only got away without stdin because it spawns one-shot.
#[test]
fn container_argv_keeps_the_dash_i_that_carries_acp_stdin() {
    let t = container();
    let args = s(&["app-server", "--listen", "stdio://"]);
    let argv = argv_for(&req(
        &t,
        "codex-cli",
        r"C:\Program Files\nodejs\codex.cmd",
        &args,
        &[],
    ))
    .unwrap();
    assert_eq!(&argv[..3], &s(&["docker", "exec", "-i"])[..]);
}

/// A host-resolved absolute path — or a Windows `.cmd` shim — does not
/// exist inside the container. The provider spec's bare name does.
#[test]
fn container_argv_uses_the_in_container_binary_not_the_host_path() {
    let t = container();
    let args = s(&["-p", "hi"]);
    let argv = argv_for(&req(
        &t,
        "cursor-cli",
        r"C:\Users\me\.local\bin\cursor-agent.cmd",
        &args,
        &[],
    ))
    .unwrap();
    let prog_at = argv.iter().position(|a| a == "c1").unwrap() + 1;
    assert_eq!(argv[prog_at], "agent");
    assert!(
        !argv.iter().any(|a| a.contains("cursor-agent")),
        "host shim leaked into the container argv: {argv:?}"
    );
    assert!(!argv.iter().any(|a| a.ends_with(".cmd")));
}

/// Local is untouched by all of this: host program verbatim, env on the
/// Command rather than in the argv, no docker anywhere.
#[test]
fn local_argv_is_the_host_program_verbatim() {
    let t = ExecTarget::Local;
    let args = s(&["app-server"]);
    let envs = vec![("K".to_string(), "V".to_string())];
    let argv = argv_for(&req(&t, "codex-cli", "/usr/local/bin/codex", &args, &envs)).unwrap();
    assert_eq!(argv, s(&["/usr/local/bin/codex", "app-server"]));
}

/// Env must reach the process INSIDE the container, which means an `-e`
/// flag per name ahead of the id. Without it the agent silently runs
/// unauthenticated.
#[test]
fn container_env_becomes_dash_e_flags_before_the_id() {
    let t = container();
    let envs = vec![("OPENAI_API_KEY".to_string(), "sk-x".to_string())];
    let argv = argv_for(&req(&t, "codex-cli", "codex", &[], &envs)).unwrap();
    let id_at = argv.iter().position(|a| a == "c1").unwrap();
    let e_at = argv.iter().position(|a| a == "-e").unwrap();
    assert!(e_at < id_at, "every -e must precede the id: {argv:?}");
    assert_eq!(argv[e_at + 1], "OPENAI_API_KEY");
}

/// `docker exec -e NAME` copies NAME's value from the docker client's
/// own environment, so that is where the values go: on the Command,
/// intact, and never on the command line, which every local user can
/// read while the turn runs.
#[test]
fn container_env_values_ride_the_docker_clients_environment() {
    let t = container();
    let envs = vec![
        ("OPENAI_API_KEY".to_string(), "sk-secret".to_string()),
        (
            "ANTHROPIC_CUSTOM_HEADERS".to_string(),
            "A: 1\nB: 2".to_string(),
        ),
        ("TOKEN".to_string(), "a=b=c".to_string()),
    ];
    let cmd = command(&req(&t, "codex-cli", "codex", &[], &envs)).unwrap();
    let std = cmd.as_std();
    let set: Vec<(String, Option<String>)> = std
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|v| v.to_string_lossy().into_owned()),
            )
        })
        .collect();
    for (k, v) in &envs {
        assert!(
            set.contains(&(k.clone(), Some(v.clone()))),
            "{k} must reach the docker client intact: {set:?}"
        );
    }
    assert!(
        !std.get_args()
            .any(|a| a.to_string_lossy().contains("sk-secret")),
        "a value reached the command line"
    );
}

#[test]
fn an_unsupported_provider_is_refused_with_its_reason() {
    let t = container();
    let err = argv_for(&req(&t, "antigravity-sdk", "python", &[], &[])).unwrap_err();
    assert!(err.to_string().contains("Python"), "err: {err}");
}

/// A provider with no spec must not silently run the host argv through
/// docker — that produces "executable file not found" with no hint which
/// of the ten agents is unmapped.
#[test]
fn an_unknown_provider_is_refused_by_name() {
    let t = container();
    let err = argv_for(&req(&t, "made-up-agent", "x", &[], &[])).unwrap_err();
    assert!(err.to_string().contains("made-up-agent"), "err: {err}");
}

/// An `ssh://` path is also a valid POSIX path, so an Unsupported target
/// must fail the spawn rather than fall through to a local one.
#[test]
fn an_unsupported_target_fails_rather_than_running_locally() {
    let t = ExecTarget::Unsupported("no ssh yet".into());
    let err = argv_for(&req(&t, "claude-code", "claude", &[], &[])).unwrap_err();
    assert_eq!(err.to_string(), "no ssh yet");
}

/// A `.cmd` shim (npm's Codex, Copilot and OpenCode) is spawned as the
/// program itself, so Rust's `Command` runs it through `cmd.exe` with the
/// quoting a batch file needs, and each argument reaches the shim as one
/// argument, exactly as given.
#[test]
fn a_windows_shim_is_spawned_directly_on_the_host() {
    let t = ExecTarget::Local;
    for (provider, shim) in [
        ("codex-cli", r"C:\Users\me\AppData\Roaming\npm\codex.cmd"),
        (
            "github-copilot",
            r"C:\Users\me\AppData\Roaming\npm\copilot.CMD",
        ),
        ("opencode", r"C:\Users\me\AppData\Roaming\npm\opencode.cmd"),
        (
            "cursor-cli",
            r"C:\Users\me\AppData\Local\cursor-agent\cursor-agent.cmd",
        ),
    ] {
        let args = s(&["acp", r#"--model=a"&b&""#]);
        let argv = argv_for(&req(&t, provider, shim, &args, &[])).unwrap();
        assert_eq!(argv, [shim, "acp", r#"--model=a"&b&""#], "{provider}");
        let cmd = command(&req(&t, provider, shim, &args, &[])).unwrap();
        assert_eq!(cmd.as_std().get_program(), shim, "{provider}");
    }
}

/// On Windows, the shim receives each argument whole and as given,
/// quotes and `&` included.
#[cfg(windows)]
#[tokio::test]
async fn a_windows_shim_gets_its_arguments_intact() {
    let dir = tempfile::tempdir().unwrap();
    let shim = dir.path().join("echo-args.cmd");
    // `%1` keeps the quotes the argument came in, as npm's `%*` does.
    std::fs::write(&shim, "@echo off\r\necho ARG=%1\r\n").unwrap();
    let shim = shim.to_string_lossy().into_owned();
    let t = ExecTarget::Local;
    let args = s(&[r#"x"&echo SPLIT&""#]);
    let out = command(&req(&t, "codex-cli", &shim, &args, &[]))
        .unwrap()
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.lines().any(|l| l.trim() == "SPLIT"),
        "the argument didn't arrive whole: {stdout}"
    );
    assert!(stdout.contains("ARG="), "{stdout}");
}

/// …and must NOT inside one. `cmd /C` would try to run Windows' shell in
/// a Linux container; the bridges that built the shim themselves leaked
/// exactly this.
#[test]
fn a_windows_shim_never_leaks_into_the_container_argv() {
    let t = container();
    let args = s(&["acp"]);
    let argv = argv_for(&req(
        &t,
        "cursor-cli",
        r"C:\Users\me\AppData\Local\cursor-agent\cursor-agent.cmd",
        &args,
        &[],
    ))
    .unwrap();
    assert!(!argv.iter().any(|a| a == "cmd" || a == "/C"), "{argv:?}");
    let id_at = argv.iter().position(|a| a == "c1").unwrap();
    assert_eq!(argv[id_at + 1], "agent");
    assert_eq!(argv[id_at + 2], "acp");
}

/// A real executable is spawned directly on either side.
#[test]
fn a_real_executable_is_not_wrapped() {
    let t = ExecTarget::Local;
    let args = s(&["acp"]);
    let argv = argv_for(&req(
        &t,
        "cursor-cli",
        "/home/me/.local/bin/agent",
        &args,
        &[],
    ))
    .unwrap();
    assert_eq!(argv, s(&["/home/me/.local/bin/agent", "acp"]));
}

/// The cwd the agent is TOLD about must be the in-container one. Handing
/// it the host path points it at a directory that does not exist on its
/// side, and the error surfaces long after the spawn looked fine.
#[test]
fn agent_workdir_is_the_in_container_path() {
    assert_eq!(agent_workdir(&container(), r"C:\Users\me\proj"), "/work");
}

#[test]
fn agent_workdir_is_the_host_path_for_a_local_target() {
    assert_eq!(
        agent_workdir(&ExecTarget::Local, r"C:\Users\me\proj"),
        r"C:\Users\me\proj"
    );
}

/// Characterisation: the argv for the one provider that already worked
/// must be byte-identical to what PR #278 produced, so migrating
/// claude.rs onto this helper is provably behaviour-preserving.
#[test]
fn claude_container_argv_has_the_expected_shape() {
    let t = ExecTarget::Container {
        id: "abc123".into(),
        workdir: "/work".into(),
    };
    let args = s(&["-p", "hi"]);
    let envs = vec![("ANTHROPIC_BASE_URL".to_string(), "http://x".to_string())];
    let argv = argv_for(&req(&t, "claude-code", "claude", &args, &envs)).unwrap();
    assert_eq!(
        argv,
        s(&[
            "docker",
            "exec",
            "-i",
            "-w",
            "/work",
            "-e",
            "ANTHROPIC_BASE_URL",
            "abc123",
            "claude",
            "-p",
            "hi",
        ])
    );
}
