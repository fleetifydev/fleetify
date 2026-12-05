use super::install_failure_detail;

/// The real-world shape: a service image (database, search engine) with
/// no package tooling. The raw `npm: not found` reads like an installer
/// bug; the message must say the image cannot host the agent and point
/// at the two actual fixes.
#[test]
fn a_missing_tool_names_the_image_as_the_problem() {
    let d = install_failure_detail(
        "claude",
        "npm install -g @anthropic-ai/claude-code",
        "sh: npm: not found",
    );
    assert!(d.contains("no `npm`"), "{d}");
    assert!(d.contains("node:22"), "{d}");
    assert!(d.contains("Compose"), "{d}");
    // The python patch tooling once collapsed Rust line-continuations
    // into literal space runs, and the mangled text shipped to the
    // user's screen ("host the              agent"). Never again.
    assert!(!d.contains("  "), "double spaces leaked into: {d}");
}

/// docker's own phrasing for a missing exec target must match too.
#[test]
fn dockers_executable_not_found_phrasing_matches() {
    let d = install_failure_detail(
        "cursor",
        "curl https://cursor.com/install -fsS | bash",
        r#"OCI runtime exec failed: "curl": executable file not found in $PATH"#,
    );
    assert!(d.contains("no `curl`"), "{d}");
}

/// A tool the command never uses must not be blamed for the failure.
#[test]
fn only_tools_the_command_uses_are_considered() {
    let d = install_failure_detail(
        "codex",
        "npm install -g @openai/codex",
        "sh: curl: not found",
    );
    assert!(!d.contains("no `curl`"), "{d}");
    assert!(d.contains("automatically"), "{d}");
}

/// Network/auth failures keep the raw reason — they are not the image's
/// fault and the dev-image advice would be wrong.
#[test]
fn other_failures_keep_the_raw_reason() {
    let d = install_failure_detail(
        "codex",
        "npm install -g @openai/codex",
        "npm ERR! network request failed",
    );
    assert!(d.contains("network request failed"), "{d}");
    assert!(!d.contains("Compose"), "{d}");
}
