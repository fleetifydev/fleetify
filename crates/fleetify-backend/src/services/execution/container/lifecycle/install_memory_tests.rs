use super::*;

/// The pre-flight's generic "not installed" persists while the setup
/// step that EXPLAINS it is transient — so the reason has to be
/// rememberable after the pill is gone.
#[test]
fn a_recorded_failure_is_readable_until_cleared() {
    let k = key("memtest-c1", "claude");
    install_failures()
        .lock()
        .unwrap()
        .insert(k.clone(), "this image has no `npm`".into());
    assert_eq!(
        last_install_failure("memtest-c1", "claude-code").as_deref(),
        Some("this image has no `npm`")
    );
    // Success clears it — the reason stops being true.
    install_failures().lock().unwrap().remove(&k);
    assert!(last_install_failure("memtest-c1", "claude-code").is_none());
}

/// Keyed per agent: codex failing must not explain a claude refusal.
#[test]
fn failures_are_scoped_to_the_agent_that_failed() {
    install_failures()
        .lock()
        .unwrap()
        .insert(key("memtest-c2", "codex"), "no npm".into());
    assert!(last_install_failure("memtest-c2", "claude-code").is_none());
    assert!(last_install_failure("memtest-c2", "codex-cli").is_some());
    install_failures()
        .lock()
        .unwrap()
        .remove(&key("memtest-c2", "codex"));
}
