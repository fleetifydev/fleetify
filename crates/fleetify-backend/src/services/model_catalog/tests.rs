use super::*;
use serde_json::json;

// ── Remote-catalog disk cache (offline / cold-start fallback) ──
fn home_guard<R>(home: &std::path::Path, f: impl FnOnce() -> R) -> R {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let prev = std::env::var("FLEETIFY_HOME").ok();
    std::env::set_var("FLEETIFY_HOME", home);
    let r = f();
    match prev {
        Some(v) => std::env::set_var("FLEETIFY_HOME", v),
        None => std::env::remove_var("FLEETIFY_HOME"),
    }
    r
}
fn sample_models() -> ProviderModelList {
    vec![ProviderModel {
        id: "claude-opus-4-8".into(),
        label: "Opus 4.8".into(),
        ctx: Some("200k".into()),
        supports_effort: Some(true),
        group: None,
        note: None,
        endpoint: None,
        effort: None,
        default: false,
        active: None,
        priority: None,
        tags: None,
        tool_call: None,
        reasoning: None,
        modalities: None,
    }]
}
#[test]
fn models_disk_cache_write_then_read_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    home_guard(tmp.path(), || {
        assert!(read_disk_cache("anthropic").is_none());
        write_disk_cache("anthropic", &sample_models());
        let got = read_disk_cache("anthropic").unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "claude-opus-4-8");
        assert_eq!(got[0].supports_effort, Some(true));
    });
}
#[test]
fn models_disk_cache_empty_not_persisted_corrupt_reads_none() {
    let tmp = tempfile::tempdir().unwrap();
    home_guard(tmp.path(), || {
        write_disk_cache("empty", &Vec::new());
        assert!(read_disk_cache("empty").is_none());
        let p = disk_cache_path("bad");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "not json").unwrap();
        assert!(read_disk_cache("bad").is_none());
    });
}
#[test]
fn persist_or_restore_round_trips_and_restores_on_empty() {
    let tmp = tempfile::tempdir().unwrap();
    home_guard(tmp.path(), || {
        let kept = persist_or_restore("anthropic", sample_models());
        assert_eq!(kept.len(), 1);
        let restored = persist_or_restore("anthropic", Vec::new());
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id, "claude-opus-4-8");
        assert!(persist_or_restore("never", Vec::new()).is_empty());
    });
}
#[test]
fn humanize_context_formats_common_windows() {
    assert_eq!(humanize_context(128_000), "128K");
    assert_eq!(humanize_context(200_000), "200K");
    assert_eq!(humanize_context(1_000_000), "1M");
    assert_eq!(humanize_context(2_000_000), "2M");
    assert_eq!(humanize_context(1_050_000), "1.1M");
    assert_eq!(humanize_context(512), "512");
}
#[test]
fn parse_catalog_pointer_reads_identity() {
    // The `/api/meta` pointer: identity is `catalogCommit`, `tag` is the
    // ref being served.
    let body = json!({
        "schemaVersion": 1,
        "tag": "v2026.08.01",
        "catalogCommit": "2340bcf",
        "assignedTag": "v2026.08.01",
        "assignedCommit": "2340bcf",
        "generatedAt": "2026-08-01T11:56:41.652Z",
        "providerCount": 16,
        "modelCount": 91
    });
    let v = parse_catalog_pointer(&body).expect("pointer parses");
    assert_eq!(v.commit.as_deref(), Some("2340bcf"));
    assert_eq!(v.tag.as_deref(), Some("v2026.08.01"));
    assert!(!v.is_staged(), "assigned == served ⇒ not in a rollout");
}
#[test]
fn parse_catalog_pointer_without_commit_is_a_miss() {
    // No identity ⇒ nothing we can compare against, so it must NOT be
    // recorded over a known-good commit (that would mask the next change).
    assert!(parse_catalog_pointer(&json!({ "tag": "main" })).is_none());
    assert!(parse_catalog_pointer(&json!({ "catalogCommit": "" })).is_none());
    assert!(parse_catalog_pointer(&json!({ "nope": 1 })).is_none());
}
#[test]
fn parse_catalog_pointer_tolerates_a_missing_tag() {
    let v = parse_catalog_pointer(&json!({ "catalogCommit": "deadbee" }))
        .expect("commit alone is a valid identity");
    assert_eq!(v.commit.as_deref(), Some("deadbee"));
    assert!(v.tag.is_none());
}
#[test]
fn staged_assignment_reports_the_candidate_not_the_served_catalog() {
    // Inside a rollout the cloud serves `main` from its own cache but
    // assigns us the candidate. Reporting the API's commit here would make
    // the fleet's version distribution lie about who is on what.
    let v = parse_catalog_pointer(&json!({
        "tag": "main",
        "catalogCommit": "aaaaaaa",
        "assignedTag": "v2026.08.01",
        "assignedCommit": null
    }))
    .expect("an assigned tag alone is a valid identity");
    assert_eq!(v.tag.as_deref(), Some("v2026.08.01"));
    assert_eq!(v.api_tag.as_deref(), Some("main"));
    assert!(
        v.commit.is_none(),
        "must NOT inherit the served catalog's commit"
    );
    assert_eq!(v.identity(), Some("v2026.08.01"));
    assert!(
        v.is_staged(),
        "assigned != served ⇒ fetch the payload from the CDN"
    );
}
#[test]
fn rollout_bucket_is_in_range_and_deterministic() {
    for id in ["a", "0e5c7f4e-1f2a-4b3c-8d9e-000000000001", ""] {
        let b = rollout_bucket(id);
        assert!(b < 100, "{id} → {b} out of range");
        assert_eq!(b, rollout_bucket(id), "same device must not hop slices");
    }
    // Different devices land in different slices (not a distribution test —
    // just that the bucket actually depends on the id).
    assert_ne!(rollout_bucket("device-a"), rollout_bucket("device-b"));
}
#[test]
fn parse_remote_catalog_api_shape() {
    // Serving-API shape: top-level `models`.
    let body = json!({
        "provider": { "id": "openai" },
        "models": [
            { "id": "gpt-5.5", "label": "GPT-5.5", "context": 1_050_000, "supports_effort": true },
            { "id": "gpt-4.1", "label": "GPT-4.1", "context": 1_000_000, "supports_effort": false }
        ]
    });
    let out = parse_remote_catalog(&body);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].id, "gpt-5.5");
    assert_eq!(out[0].ctx.as_deref(), Some("1.1M"));
    assert_eq!(out[0].supports_effort, Some(true));
    assert_eq!(out[1].supports_effort, Some(false));
}
#[test]
fn parse_remote_catalog_jsdelivr_shape() {
    // jsDelivr per-provider file: `provider.models`.
    let body = json!({
        "schemaVersion": 1, "commit": "abc",
        "provider": {
            "id": "claude-code", "name": "Claude Code", "kind": "cli",
            "models": [
                { "id": "claude-opus-4-8", "label": "Opus 4.8", "context": 1_000_000, "supports_effort": true, "effort": {"kind":"levels","levels":["low","high"],"default":"high"} }
            ]
        }
    });
    let out = parse_remote_catalog(&body);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "claude-opus-4-8");
    assert_eq!(out[0].label, "Opus 4.8");
    assert_eq!(out[0].ctx.as_deref(), Some("1M"));
    assert_eq!(out[0].supports_effort, Some(true));
    // effort passes through verbatim
    let effort = serde_json::json!({"kind":"levels","levels":["low","high"],"default":"high"});
    assert_eq!(out[0].effort.as_ref(), Some(&effort));
}
#[test]
fn parse_remote_catalog_carries_default() {
    let body = serde_json::json!({
        "models": [
            {"id": "a", "label": "A", "default": true},
            {"id": "b", "label": "B"}
        ]
    });
    let models = parse_remote_catalog(&body);
    assert!(models.iter().find(|m| m.id == "a").unwrap().default);
    assert!(!models.iter().find(|m| m.id == "b").unwrap().default);
}
#[test]
fn parse_remote_catalog_carries_group_and_endpoint() {
    // Perplexity Agent entries carry the picker group + endpoint override.
    let body = json!({ "models": [
        {
            "id": "anthropic/claude-opus-4-7", "label": "Claude Opus 4.7",
            "context": 1_000_000, "supports_effort": true,
            "group": "Agent API", "note": null, "endpoint": "/v1/agent"
        }
    ]});
    let out = parse_remote_catalog(&body);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].group.as_deref(), Some("Agent API"));
    assert_eq!(out[0].endpoint.as_deref(), Some("/v1/agent"));
    // Explicit JSON null collapses to None (omitted from the wire shape).
    assert_eq!(out[0].note, None);
}
#[test]
fn parse_remote_catalog_treats_null_effort_as_absent() {
    // An explicit JSON null effort collapses to None so it's omitted from
    // the wire shape, mirroring the `note: null -> None` behaviour.
    let body = json!({ "models": [
        { "id": "m1", "label": "M1", "effort": null }
    ]});
    let out = parse_remote_catalog(&body);
    assert_eq!(out.len(), 1);
    assert!(out[0].effort.is_none());
}
#[test]
fn parse_remote_catalog_handles_missing_or_bad_payload() {
    assert!(parse_remote_catalog(&json!({})).is_empty());
    assert!(parse_remote_catalog(&json!({ "models": "nope" })).is_empty());
    // An entry without an id is skipped.
    assert!(parse_remote_catalog(&json!({ "models": [{ "label": "x" }] })).is_empty());
}
#[test]
fn models_api_base_defaults_to_prod() {
    // Only assert the default when the override isn't set in this process,
    // to avoid clobbering a CI-provided value (env is process-global).
    if std::env::var("FLEETIFY_MODELS_API").is_err() {
        assert_eq!(models_api_base(), "https://fleetify.dev/api");
    }
    assert!(!models_cdn_tag().is_empty());
}
