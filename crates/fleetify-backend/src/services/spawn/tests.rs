use super::hints::*;
use super::*;

#[test]
fn raw_spawn_parses_from_json() {
    let raw: RawSpawn = serde_json::from_str(
            r#"{"title":"code-reviewer","project":"xyz-backend","tool":"claude-code","model":"opus 4.8","perm":"bypass","template":"code_review"}"#,
        )
        .unwrap();
    assert_eq!(raw.title.as_deref(), Some("code-reviewer"));
    assert_eq!(raw.model.as_deref(), Some("opus 4.8"));
    assert_eq!(raw.task, None);
}

fn raw(json: &str) -> RawSpawn {
    serde_json::from_str(json).unwrap()
}

#[test]
fn resolve_tool_exact_and_alias() {
    assert_eq!(resolve_tool("claude-code"), Some("claude-code"));
    assert_eq!(resolve_tool("Claude Code"), Some("claude-code"));
    assert_eq!(resolve_tool("OpenAI"), Some("openai"));
    assert_eq!(resolve_tool("totally-unknown-xyz"), None);
}

#[test]
fn resolve_model_opus_48() {
    match resolve_model(Some("claude-code"), "opus 4.8") {
        ModelResolution::One(id) => assert_eq!(id, "claude-opus-4-8"),
        other => panic!("expected One(claude-opus-4-8), got {other:?}"),
    }
}

/// OpenRouter's `vendor/model` mirrors of first-party models stay out of
/// the global scan, but a hint scoped to OpenRouter still finds them.
#[test]
fn resolve_model_scoped_to_openrouter_finds_its_slug() {
    match resolve_model(Some("openrouter"), "opus 4.8") {
        ModelResolution::One(id) => assert_eq!(id, "anthropic/claude-opus-4.8"),
        other => panic!("expected One(anthropic/claude-opus-4.8), got {other:?}"),
    }
}

#[test]
fn resolve_model_unknown_is_none() {
    assert!(matches!(
        resolve_model(Some("claude-code"), "totally-made-up-model"),
        ModelResolution::None
    ));
}

#[test]
fn resolve_permission_phrases() {
    assert_eq!(
        resolve_permission("claude-code", "bypass all permissions"),
        Some("bypassPermissions")
    );
    assert_eq!(
        resolve_permission("claude-code", "full auto"),
        Some("bypassPermissions")
    );
    assert_eq!(resolve_permission("claude-code", "ask"), Some("default"));
    assert_eq!(resolve_permission("claude-code", "plan only"), Some("plan"));
    assert_eq!(
        resolve_permission("claude-code", "bypassPermissions"),
        Some("bypassPermissions")
    );
    assert_eq!(resolve_permission("claude-code", "gibberish"), None);
}

#[test]
fn resolve_template_keywords() {
    // "code review" has no backend builtin template → None (the agent is
    // still a reviewer by name/task; we never set a bogus template id).
    assert_eq!(resolve_template("code reviewer"), None);
    assert_eq!(resolve_template("knitting"), None);
}

#[test]
fn resolve_effort_levels() {
    assert_eq!(resolve_effort("max"), Some("max"));
    assert_eq!(resolve_effort("HIGH"), Some("high"));
    assert_eq!(resolve_effort("nonsense"), None);
}

#[test]
fn default_model_for_pins_nothing_by_default() {
    // No agent is currently pinned — every tool keeps its own built-in
    // default, so `None` ("don't pin") is returned across the board.
    assert_eq!(default_model_for("claude-code"), None);
    assert_eq!(default_model_for("codex-cli"), None);
    assert_eq!(default_model_for("totally-unknown"), None);
}

#[test]
fn resolve_project_basename_match() {
    let known = vec![
        "/home/u/work/xyz-backend".to_string(),
        "/home/u/work/frontend".to_string(),
    ];
    match resolve_project("xyz-backend", &known) {
        ProjectResolution::One(p) => assert_eq!(p, "/home/u/work/xyz-backend"),
        other => panic!("expected One, got {other:?}"),
    }
    assert!(matches!(
        resolve_project("nope", &known),
        ProjectResolution::None
    ));
}

#[test]
fn resolve_project_ambiguous() {
    let known = vec!["/a/api".to_string(), "/b/api".to_string()];
    match resolve_project("api", &known) {
        ProjectResolution::Many(ps) => assert_eq!(ps.len(), 2),
        other => panic!("expected Many, got {other:?}"),
    }
}

#[test]
fn resolve_full_no_gaps() {
    let known = vec!["/home/u/xyz-backend".to_string()];
    let r = resolve(
        &raw(
            r#"{"title":"code-reviewer","project":"xyz-backend","tool":"claude code","model":"opus 4.8","perm":"bypass","template":"code_review","task":"review the open PR"}"#,
        ),
        &known,
    );
    assert!(r.gaps.is_empty(), "expected no gaps, got {:?}", r.gaps);
    assert_eq!(r.spec.tool.as_deref(), Some("claude-code"));
    assert_eq!(r.spec.model_name.as_deref(), Some("claude-opus-4-8"));
    assert_eq!(r.spec.permission_mode.as_deref(), Some("bypassPermissions"));
    assert_eq!(r.spec.project_path.as_deref(), Some("/home/u/xyz-backend"));
    assert_eq!(r.spec.first_task.as_deref(), Some("review the open PR"));
    // "code_review" has no backend builtin template → agent_template stays None.
    assert_eq!(r.spec.agent_template, None);
    // Worktree not mentioned → unset (create() defaults it OFF).
    assert_eq!(r.spec.use_worktree, None);
}

#[test]
fn resolve_missing_project_is_gap() {
    let r = resolve(&raw(r#"{"title":"x","tool":"claude-code"}"#), &[]);
    assert!(r
        .gaps
        .iter()
        .any(|g| g.field == "project_path" && g.reason == GapReason::Missing));
}

#[test]
fn resolve_missing_task_is_not_a_gap() {
    // No first task ⇒ no gap: the user-facing paths substitute
    // DEFAULT_KICKOFF_TASK so the agent is created and started without
    // any confirmation form.
    let known = vec!["/home/u/test_a".to_string()];
    let r = resolve(
        &raw(r#"{"title":"codex-test_a","project":"test_a","tool":"codex-cli"}"#),
        &known,
    );
    assert!(r.gaps.is_empty(), "expected no gaps, got {:?}", r.gaps);
    assert_eq!(r.spec.first_task, None);
    // Whitespace-only task normalises to None the same way.
    let r = resolve(
        &raw(r#"{"project":"test_a","tool":"codex-cli","task":"   "}"#),
        &known,
    );
    assert!(r.gaps.is_empty());
    assert_eq!(r.spec.first_task, None);
}

#[test]
fn resolve_unresolvable_hints_fall_back_without_gaps() {
    // Only project_path can gap — bogus tool/model/perm hints degrade to
    // None (auto-pick / provider default / ask) instead of opening a form.
    let known = vec!["/home/u/test_a".to_string()];
    let r = resolve(
        &raw(
            r#"{"project":"test_a","tool":"qwerty-unknown","model":"made-up-9000","perm":"gibberish","task":"do x"}"#,
        ),
        &known,
    );
    assert!(r.gaps.is_empty(), "expected no gaps, got {:?}", r.gaps);
    assert_eq!(r.spec.tool, None);
    assert_eq!(r.spec.model_name, None);
    assert_eq!(r.spec.permission_mode, None);
}

#[test]
fn resolve_passes_worktree_through() {
    let known = vec!["/home/u/test_a".to_string()];
    let r = resolve(
        &raw(r#"{"project":"test_a","tool":"codex-cli","task":"do x","worktree":true}"#),
        &known,
    );
    assert_eq!(r.spec.use_worktree, Some(true));
    let r = resolve(
        &raw(r#"{"project":"test_a","tool":"codex-cli","task":"do x","worktree":false}"#),
        &known,
    );
    assert_eq!(r.spec.use_worktree, Some(false));
}
