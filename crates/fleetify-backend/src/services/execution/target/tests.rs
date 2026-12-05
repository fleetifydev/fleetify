use super::*;

#[test]
fn plain_paths_are_local() {
    assert_eq!(parse(r"C:\Users\me\proj"), ExecTarget::Local);
    assert_eq!(parse("/home/me/proj"), ExecTarget::Local);
    assert_eq!(parse(""), ExecTarget::Local);
}

#[test]
fn docker_marker_splits_at_first_slash() {
    assert_eq!(
        parse("docker://abc123/work/repo"),
        ExecTarget::Container {
            id: "abc123".into(),
            workdir: "/work/repo".into()
        }
    );
}

/// The format the picker ACTUALLY emits. `buildContainerUrl` in
/// docker-container-panel.tsx is `docker://${id}${cleanPath}` with
/// cleanPath forced to a leading slash — there is no colon, even
/// though the doc comment claimed one. A parser written against the
/// comment would never match a real path; this test pins the code.
#[test]
fn parses_exactly_what_the_picker_emits() {
    let id = "f3a9b2c1d4e5";
    let path = "/usr/src/app";
    let emitted = format!("docker://{id}{path}");
    assert_eq!(
        parse(&emitted),
        ExecTarget::Container {
            id: id.into(),
            workdir: path.into()
        }
    );
}

#[test]
fn id_with_no_path_defaults_to_root() {
    assert_eq!(
        parse("docker://abc123"),
        ExecTarget::Container {
            id: "abc123".into(),
            workdir: "/".into()
        }
    );
}

#[test]
fn container_names_may_contain_dot_dash_underscore() {
    assert_eq!(
        parse("docker://my_app-1.2/srv"),
        ExecTarget::Container {
            id: "my_app-1.2".into(),
            workdir: "/srv".into()
        }
    );
}

/// A malformed marker must NOT degrade to Local — that is precisely
/// the silent-wrong-directory bug this work exists to remove.
#[test]
fn malformed_ids_are_unsupported_never_local() {
    for bad in [
        "docker://-flag/x",
        "docker://;rm -rf //x",
        "docker:///x",
        "docker://",
    ] {
        match parse(bad) {
            ExecTarget::Unsupported(_) => {}
            other => panic!("{bad} parsed as {other:?}, expected Unsupported"),
        }
    }
}

#[test]
fn ssh_is_unsupported_with_a_readable_reason() {
    match parse("ssh://me@host:22/home/me/proj") {
        ExecTarget::Unsupported(reason) => {
            assert!(
                reason.to_lowercase().contains("ssh"),
                "reason was: {reason}"
            );
        }
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

/// A scheme we do not execute must NOT degrade to `Local`. `parse` used
/// to `strip_prefix("docker://")` and return `Local` on failure, so a
/// future `podman://c1/work` became a host path — precisely the
/// silent-wrong-directory bug this module exists to prevent.
#[test]
fn unknown_schemes_are_unsupported_never_local() {
    for s in ["podman://c1/work", "wsl://distro/home", "k8s://ns/pod"] {
        match parse(s) {
            ExecTarget::Unsupported(_) => {}
            other => panic!("{s} parsed as {other:?}, expected Unsupported"),
        }
    }
}

/// The flip side: a colon in a real path is not a scheme. A Windows
/// drive letter and a POSIX filename containing `:` must stay `Local`,
/// or the scheme guard above would break every Windows session.
#[test]
fn colons_that_are_not_schemes_stay_local() {
    assert_eq!(parse(r"C:\Users\me\proj"), ExecTarget::Local);
    assert_eq!(parse("/home/me/a:b"), ExecTarget::Local);
    assert_eq!(parse(r"\\?\C:\Users\me\proj"), ExecTarget::Local);
    assert_eq!(parse("relative/path"), ExecTarget::Local);
}

#[test]
fn validate_accepts_a_container_marker_unchanged() {
    assert_eq!(
        validate_project_path("docker://abc123/work/repo"),
        Ok("docker://abc123/work/repo".to_string())
    );
}

#[test]
fn validate_rejects_ssh_with_the_parsers_own_reason() {
    let err = validate_project_path("ssh://me@host/srv").unwrap_err();
    assert!(err.to_lowercase().contains("ssh"), "reason was: {err}");
}

#[test]
fn validate_rejects_a_malformed_container_marker() {
    let err = validate_project_path("docker://-flag/x").unwrap_err();
    assert!(err.contains("container id"), "reason was: {err}");
}

#[test]
fn validate_rejects_a_host_path_that_is_not_a_directory() {
    let err = validate_project_path("/definitely/not/a/real/dir/xyzzy").unwrap_err();
    assert!(err.contains("does not exist"), "reason was: {err}");
}

/// The canonicalising behaviour the old inline `is_dir()` guard had must
/// survive the move into the validator: a real host dir comes back
/// canonical (and free of the Windows verbatim prefix), not verbatim.
#[test]
fn validate_canonicalises_a_real_host_directory() {
    let tmp = std::env::temp_dir();
    let got = validate_project_path(&tmp.to_string_lossy()).expect("temp dir is a directory");
    assert!(!got.starts_with(r"\\?\"), "verbatim prefix leaked: {got}");
    assert!(!got.is_empty());
}

#[test]
fn only_local_paths_are_host_paths() {
    assert!(is_host_path("/home/me/proj"));
    assert!(is_host_path(r"C:\proj"));
    // Files live inside the container; host git has nothing to carve.
    assert!(!is_host_path("docker://abc123/work"));
    // Not executable at all, so certainly not a host path.
    assert!(!is_host_path("ssh://me@host/srv"));
    assert!(!is_host_path("docker://-bad/x"));
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn local_argv_is_program_then_args_and_ignores_envs() {
    // Local mode sets env on the Command itself, not in argv.
    let envs = vec![("K".to_string(), "V".to_string())];
    let argv = build_argv(&ExecTarget::Local, "claude", &s(&["-p", "hi"]), &envs).unwrap();
    assert_eq!(argv, s(&["claude", "-p", "hi"]));
}

#[test]
fn container_argv_places_env_flags_before_the_id() {
    let target = ExecTarget::Container {
        id: "abc123".into(),
        workdir: "/work".into(),
    };
    let envs = vec![
        ("ANTHROPIC_BASE_URL".to_string(), "http://x".to_string()),
        ("FOO".to_string(), "bar".to_string()),
    ];
    let argv = build_argv(&target, "claude", &s(&["-p", "hi"]), &envs).unwrap();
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
            "-e",
            "FOO",
            "abc123",
            "claude",
            "-p",
            "hi",
        ])
    );
    // The ordering is load-bearing: an `-e` after the id would be
    // passed to the in-container program instead of to docker.
    let id_at = argv.iter().position(|a| a == "abc123").unwrap();
    let last_e = argv.iter().rposition(|a| a == "-e").unwrap();
    assert!(
        last_e < id_at,
        "every -e flag must precede the container id"
    );
}

/// Values are often credentials, and a command line is readable by
/// every local user for as long as the process runs. Only the names go
/// on it; `spawn::command` hands docker the values in its environment.
#[test]
fn container_argv_carries_env_names_but_never_their_values() {
    let target = ExecTarget::Container {
        id: "c1".into(),
        workdir: "/w".into(),
    };
    let envs = vec![
        ("OPENAI_API_KEY".to_string(), "sk-secret".to_string()),
        (
            "ANTHROPIC_CUSTOM_HEADERS".to_string(),
            "A: 1\nB: 2".to_string(),
        ),
    ];
    let argv = build_argv(&target, "codex", &[], &envs).unwrap();
    assert!(
        argv.windows(2).any(|w| w == ["-e", "OPENAI_API_KEY"]),
        "{argv:?}"
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["-e", "ANTHROPIC_CUSTOM_HEADERS"]),
        "{argv:?}"
    );
    assert!(
        !argv
            .iter()
            .any(|a| a.contains("sk-secret") || a.contains("A: 1")),
        "a value reached the command line: {argv:?}"
    );
}

#[test]
fn unsupported_targets_error_rather_than_building_an_argv() {
    let t = ExecTarget::Unsupported("nope".into());
    assert_eq!(build_argv(&t, "claude", &[], &[]), Err("nope".to_string()));
}
