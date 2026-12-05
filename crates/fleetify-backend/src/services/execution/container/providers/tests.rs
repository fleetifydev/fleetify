use super::*;

/// Every canonical provider id needs an explicit entry. A provider added
/// later without one falls into `spec_for(..) == None`, which callers
/// turn into a refusal — correct, but the point of Stage 1 is that all
/// ten are answered deliberately rather than by omission.
#[test]
fn every_canonical_provider_has_a_spec() {
    for id in [
        "claude-code",
        "codex-cli",
        "kimi-code",
        "cursor-cli",
        "grok-build",
        "opencode",
        "github-copilot",
        "hermes-agent",
        "antigravity-cli",
        "antigravity-sdk",
    ] {
        assert!(spec_for(id).is_some(), "no container spec for {id}");
    }
}

#[test]
fn an_unknown_provider_has_no_spec() {
    assert!(spec_for("made-up-agent").is_none());
}

/// Codex's own sandbox is Landlock/seccomp on Linux and Seatbelt on
/// macOS. Neither exists inside an ordinary container, so any other tier
/// refuses to start.
#[test]
fn codex_forces_full_access_because_landlock_is_unavailable_in_a_container() {
    assert_eq!(CODEX_CONTAINER_SANDBOX, "danger-full-access");
}

/// …and it must NOT ride argv. Fleetify runs `codex app-server`, which
/// takes the tier over the protocol; a `--sandbox` flag on the command
/// line is silently ignored, so a well-meaning "just add it to
/// sandbox_args" edit would look right and change nothing.
#[test]
fn codex_sandbox_is_not_passed_as_argv() {
    assert!(
        spec_for("codex-cli").unwrap().sandbox_args.is_empty(),
        "codex takes its sandbox over thread/start, not argv"
    );
}

/// The host resolution prefers `cursor-agent` and wraps it in a cmd.exe
/// shim on Windows. Inside the container the binary on PATH is `agent`.
#[test]
fn cursor_uses_the_in_container_binary_not_the_host_shim() {
    assert_eq!(spec_for("cursor-cli").unwrap().binary, "agent");
}

/// `--force` belongs to `agent -p` (print mode). Fleetify drives
/// `agent acp`, where permissions ride the protocol — passing a
/// print-mode flag there risks an unknown-option exit that closes the
/// stream before the handshake.
#[test]
fn cursor_does_not_pass_print_mode_flags_to_acp_mode() {
    assert!(spec_for("cursor-cli").unwrap().sandbox_args.is_empty());
}

/// xAI's SDK reads XAI_API_KEY; GROK_API_KEY is a non-standard name.
#[test]
fn grok_forwards_the_standard_xai_key_name() {
    assert_eq!(spec_for("grok-build").unwrap().auth_env, &["XAI_API_KEY"]);
}

/// opencode keeps credentials in the XDG *data* dir, not the config home.
#[test]
fn opencode_credentials_are_in_the_xdg_data_dir() {
    assert_eq!(
        spec_for("opencode").unwrap().credential_files,
        &[CredentialFile::at(".local/share/opencode/auth.json")]
    );
}

/// The copy writes each file under the container user's home, so every
/// target is a plain relative file path: no leading `/`, no `..`, no
/// empty part, and never just a folder.
#[test]
fn every_credential_target_is_a_relative_file_path() {
    for id in [
        "claude-code",
        "codex-cli",
        "kimi-code",
        "cursor-cli",
        "grok-build",
        "opencode",
        "github-copilot",
        "hermes-agent",
        "antigravity-cli",
    ] {
        let files = spec_for(id).unwrap().credential_files;
        assert!(!files.is_empty(), "{id} lists no sign-in file");
        for f in files {
            for path in [f.host, f.container] {
                assert!(!path.starts_with('/'), "{id}: {path}");
                assert!(
                    path.split('/').all(|part| !part.is_empty() && part != ".."),
                    "{id}: {path}"
                );
                assert!(path.contains('/'), "{id}: {path} is not inside a folder");
            }
        }
    }
}

/// claude-code must NOT carry --dangerously-skip-permissions statically:
/// the CLI rejects it as root, and a plain `docker run` container is
/// root. The flag is added later, once the container user is known.
#[test]
fn claude_does_not_hardcode_skip_permissions() {
    assert!(spec_for("claude-code").unwrap().sandbox_args.is_empty());
}

/// `agy` documents no env-var auth at all — headless mode runs off a
/// prior interactive login, so there is nothing to inject.
#[test]
fn antigravity_cli_has_no_env_auth_path() {
    assert!(spec_for("antigravity-cli").unwrap().auth_env.is_empty());
}

/// …and it is refused for now for a bigger reason than credentials: the
/// bridge needs a PTY, writes agy's trust + MCP config into agy_home on
/// the host before every turn, and reads the turn back out of a host
/// transcript file. The refusal has to say what to do instead.
#[test]
fn antigravity_cli_is_refused_with_an_actionable_reason() {
    match spec_for("antigravity-cli").unwrap().support {
        ContainerSupport::Unsupported(reason) => {
            assert!(reason.contains("terminal"), "reason: {reason}");
            assert!(reason.contains("local folder"), "reason: {reason}");
        }
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

#[test]
fn antigravity_sdk_is_refused_with_a_reason() {
    match spec_for("antigravity-sdk").unwrap().support {
        ContainerSupport::Unsupported(reason) => {
            assert!(reason.contains("Python"), "reason: {reason}");
            assert!(
                reason.contains("local folder"),
                "the refusal must say what to do instead: {reason}"
            );
        }
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

/// A binary name is what gets exec'd inside the container, so it must be
/// a bare command — never a path, never a shim. This catches a
/// well-meaning edit that pastes a host resolution in here.
#[test]
fn every_supported_binary_is_a_bare_command_name() {
    for id in [
        "claude-code",
        "codex-cli",
        "kimi-code",
        "cursor-cli",
        "grok-build",
        "opencode",
        "github-copilot",
        "hermes-agent",
        "antigravity-cli",
    ] {
        let b = spec_for(id).unwrap().binary;
        assert!(!b.is_empty(), "{id} has no binary");
        assert!(
            !b.contains('/') && !b.contains('\\') && !b.ends_with(".cmd") && !b.ends_with(".exe"),
            "{id} binary '{b}' looks like a host path, not an in-container command"
        );
    }
}

/// Every provider that can run in a container must know how to install
/// itself into one Fleetify provisions — otherwise "start from an image"
/// only works for images that happen to pre-bundle the CLI. The commands
/// come from each bridge's own "not found" error message, so the
/// auto-install and the manual instruction can never disagree.
#[test]
fn every_supported_provider_has_an_install_command() {
    for id in [
        "claude-code",
        "codex-cli",
        "kimi-code",
        "cursor-cli",
        "grok-build",
        "opencode",
        "github-copilot",
        "hermes-agent",
    ] {
        let s = spec_for(id).unwrap();
        let cmd = s
            .install_sh
            .unwrap_or_else(|| panic!("{id} has no install_sh"));
        assert!(!cmd.trim().is_empty());
    }
    // The refused providers install nothing — there is no point.
    assert!(spec_for("antigravity-cli").unwrap().install_sh.is_none());
    assert!(spec_for("antigravity-sdk").unwrap().install_sh.is_none());
}
