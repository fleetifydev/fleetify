use super::*;
use std::path::Path;

/// These tests mutate PROCESS env, which every other test in the binary
/// shares. Serialise them against each other so a sibling's `set_var`
/// can't land between this test's own set and read.
fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 127.0.0.1 inside a container IS the container. A proxy-backed session
/// silently reaches nothing without this — the agent just runs
/// unauthenticated, which is the worst failure available.
#[test]
fn loopback_hosts_are_rewritten_to_the_host_gateway() {
    assert_eq!(
        rewrite_loopback("http://127.0.0.1:4000/v1"),
        "http://host.docker.internal:4000/v1"
    );
    assert_eq!(
        rewrite_loopback("http://localhost:8765"),
        "http://host.docker.internal:8765"
    );
    assert_eq!(
        rewrite_loopback("https://0.0.0.0:443/x?y=1"),
        "https://host.docker.internal:443/x?y=1"
    );
    // No port at all.
    assert_eq!(
        rewrite_loopback("http://localhost/v1"),
        "http://host.docker.internal/v1"
    );
}

#[test]
fn non_loopback_urls_are_left_alone() {
    for url in [
        "https://api.anthropic.com",
        "https://api.openai.com/v1",
        // A host that merely CONTAINS the string must not be rewritten —
        // this is why the host is compared exactly rather than replaced.
        "https://localhost.evil.com/x",
        "https://my-localhost:9000/v1",
        "not a url at all",
    ] {
        assert_eq!(rewrite_loopback(url), url, "should not rewrite {url}");
    }
}

#[test]
fn userinfo_survives_the_rewrite() {
    assert_eq!(
        rewrite_loopback("http://user:pass@127.0.0.1:4000/v1"),
        "http://user:pass@host.docker.internal:4000/v1"
    );
}

/// Tier A forwards the provider's own key and nothing else.
#[test]
fn tier_a_forwards_the_providers_own_key() {
    let _g = env_guard();
    std::env::set_var("KIMI_API_KEY", "kimi-secret");
    let r = resolve("kimi-code", false, None);
    assert!(r
        .envs
        .iter()
        .any(|(k, v)| k == "KIMI_API_KEY" && v == "kimi-secret"));
    assert!(r.missing_credential.is_none());
    std::env::remove_var("KIMI_API_KEY");
}

fn copy(source: std::path::PathBuf, target: &'static str) -> CredentialCopy {
    CredentialCopy { source, target }
}

/// A temporary home holding `files` (host paths relative to it).
fn home_with(files: &[&str]) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    for f in files {
        let p = home.path().join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "{}").unwrap();
    }
    home
}

/// Kimi Code's device-flow token is `~/.kimi-code/credentials/kimi-code.json`,
/// so that file is what Tier B copies.
#[test]
fn tier_b_copies_kimi_codes_sign_in_file() {
    let home = home_with(&[".kimi-code/credentials/kimi-code.json"]);
    let r = resolve("kimi-code", true, Some(home.path()));
    assert_eq!(
        r.copies,
        [copy(
            home.path().join(".kimi-code/credentials/kimi-code.json"),
            ".kimi-code/credentials/kimi-code.json"
        )]
    );
}

/// Tier B copies ONLY that provider's sign-in file: never a folder,
/// never $HOME, never ~/.ssh.
#[test]
fn tier_b_copies_only_the_providers_own_sign_in_file() {
    let home = home_with(&[
        ".codex/auth.json",
        ".codex/config.toml",
        ".claude/.credentials.json",
        ".claude/settings.json",
    ]);
    let r = resolve("codex-cli", true, Some(home.path()));
    assert_eq!(
        r.copies,
        [copy(
            home.path().join(".codex/auth.json"),
            ".codex/auth.json"
        )]
    );
    let r = resolve("claude-code", true, Some(home.path()));
    assert_eq!(
        r.copies,
        [copy(
            home.path().join(".claude/.credentials.json"),
            ".claude/.credentials.json"
        )]
    );
    assert!(r.missing_credential.is_none(), "{:?}", r.missing_credential);
    assert!(r.note.is_none(), "a copy needs no note: {:?}", r.note);
}

/// The folder a CLI keeps its sign-in in also holds its settings, hooks
/// and MCP config, which the CLI on this machine runs commands from. No
/// provider's copy is that folder, or anything outside it.
#[test]
fn tier_b_never_copies_a_whole_folder() {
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
        let listed: Vec<&str> = spec_for(id)
            .unwrap()
            .credential_files
            .iter()
            .map(|f| f.host)
            .collect();
        let home = home_with(&listed);
        let home = home.path();
        let r = resolve(id, true, Some(home));
        assert_eq!(r.copies.len(), listed.len(), "{id}");
        for c in &r.copies {
            assert!(
                c.source.is_file(),
                "{id}: {} is not a file",
                c.source.display()
            );
            assert!(c.source.starts_with(home), "{id}: {}", c.source.display());
            assert_ne!(
                c.source.parent(),
                Some(home),
                "{id}: {}",
                c.source.display()
            );
            assert!(!c.source.to_string_lossy().contains(".ssh"), "{id}");
        }
    }
}

/// Cursor keeps its tokens in the XDG config dir on Linux and in
/// AppData on Windows; inside a Linux container it reads the XDG path.
#[test]
fn tier_b_copies_cursors_tokens_to_where_linux_cursor_reads_them() {
    let host = if cfg!(windows) {
        "AppData/Roaming/Cursor/auth.json"
    } else {
        ".config/cursor/auth.json"
    };
    let home = home_with(&[host]);
    let r = resolve("cursor-cli", true, Some(home.path()));
    assert_eq!(
        r.copies,
        [copy(home.path().join(host), ".config/cursor/auth.json")]
    );
}

/// Only files this machine has are copied. With none (Claude Code,
/// Cursor and Copilot keep the login in the macOS keychain), nothing is
/// copied and the turn still runs: the user may have signed the agent in
/// inside the container, and if not, the CLI says so itself. A note says
/// where Fleetify looked.
#[test]
fn tier_b_with_no_sign_in_file_copies_nothing_and_proceeds_with_a_note() {
    let _g = env_guard();
    std::env::remove_var("KIMI_API_KEY");
    std::env::remove_var("MOONSHOT_API_KEY");
    let home = home_with(&[]);
    // A folder where the file should be is not a file.
    std::fs::create_dir_all(home.path().join(".kimi-code/credentials/kimi-code.json")).unwrap();
    let r = resolve("kimi-code", true, Some(home.path()));
    assert!(r.copies.is_empty(), "{:?}", r.copies);
    assert!(
        r.missing_credential.is_none(),
        "must not refuse: {:?}",
        r.missing_credential
    );
    let note = r.note.expect("a note says nothing was copied");
    assert!(note.contains("kimi-code.json"), "names the file: {note}");
    assert!(note.contains("Nothing was copied"), "{note}");
}

#[test]
fn tier_b_off_copies_nothing() {
    let r = resolve("codex-cli", false, Some(Path::new("/home/me")));
    assert!(r.copies.is_empty());
}

/// Tier C says so BEFORE the spawn, naming both fixes — which one applies
/// depends on whether the user has a key or a subscription.
#[test]
fn tier_c_reports_the_gap_with_both_remedies() {
    let _g = env_guard();
    std::env::remove_var("KIMI_API_KEY");
    std::env::remove_var("MOONSHOT_API_KEY");
    let r = resolve("kimi-code", false, None);
    let msg = r.missing_credential.expect("should report the gap");
    assert!(msg.contains("KIMI_API_KEY"), "msg: {msg}");
    assert!(msg.contains("kimi"), "msg should name the login: {msg}");
    assert!(
        msg.contains("copy of my"),
        "msg should name the option: {msg}"
    );
}

/// A GitHub Actions installation token is not user-scoped and Copilot CLI
/// rejects it with a confusing error. Catch it here instead.
#[test]
fn copilot_refuses_an_actions_installation_token() {
    let _g = env_guard();
    for v in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
        std::env::remove_var(v);
    }
    std::env::set_var("GH_TOKEN", "ghs_aninstallationtoken");
    let r = resolve("github-copilot", false, None);
    assert!(
        !r.envs.iter().any(|(k, _)| k == "GH_TOKEN"),
        "a ghs_ token must not be forwarded: {:?}",
        r.envs
    );
    let msg = r.missing_credential.expect("should explain why");
    assert!(msg.contains("ghs_"), "msg: {msg}");
    assert!(msg.contains("user-scoped"), "msg: {msg}");
    std::env::remove_var("GH_TOKEN");
}

/// …but a real user token later in the preference order still wins.
#[test]
fn copilot_prefers_a_real_token_over_an_installation_token() {
    let _g = env_guard();
    for v in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
        std::env::remove_var(v);
    }
    std::env::set_var("GH_TOKEN", "ghs_installation");
    std::env::set_var("GITHUB_TOKEN", "github_pat_real");
    let r = resolve("github-copilot", false, None);
    assert!(r
        .envs
        .iter()
        .any(|(k, v)| k == "GITHUB_TOKEN" && v == "github_pat_real"));
    assert!(r.missing_credential.is_none(), "{:?}", r.missing_credential);
    std::env::remove_var("GH_TOKEN");
    std::env::remove_var("GITHUB_TOKEN");
}

/// A provider with no env-var login at all (antigravity) must say that
/// plainly rather than name a variable that does not exist.
#[test]
fn a_provider_with_no_env_auth_is_refused_by_its_own_reason() {
    let r = resolve("antigravity-cli", false, None);
    let msg = r.missing_credential.expect("should report");
    assert!(msg.contains("terminal"), "msg: {msg}");
}

/// Whatever crosses gets its loopback URLs rewritten on the way out —
/// otherwise a forwarded base URL points the agent at itself.
#[test]
fn forwarded_urls_are_loopback_rewritten() {
    let _g = env_guard();
    std::env::set_var("ANTHROPIC_API_KEY", "http://127.0.0.1:4000");
    let r = resolve("claude-code", false, None);
    assert!(
        r.envs
            .iter()
            .any(|(_, v)| v == "http://host.docker.internal:4000"),
        "{:?}",
        r.envs
    );
    std::env::remove_var("ANTHROPIC_API_KEY");
}
