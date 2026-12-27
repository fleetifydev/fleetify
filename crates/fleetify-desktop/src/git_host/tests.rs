use super::*;

#[test]
fn requested_method_is_honored_when_available() {
    assert_eq!(
        pick_method(Some("oauth"), true, true, None),
        Some(AuthMethod::Rest)
    );
    assert_eq!(
        pick_method(Some("gh"), true, true, None),
        Some(AuthMethod::Gh)
    );
}

#[test]
fn requested_method_unavailable_returns_none() {
    assert_eq!(pick_method(Some("oauth"), false, true, None), None);
    assert_eq!(pick_method(Some("gh"), true, false, None), None);
}

#[test]
fn stored_choice_wins_then_link_then_gh() {
    assert_eq!(
        pick_method(None, true, true, Some("cli")),
        Some(AuthMethod::Gh)
    );
    assert_eq!(
        pick_method(None, true, true, Some("oauth")),
        Some(AuthMethod::Rest)
    );
    // No stored choice: OAuth link beats gh.
    assert_eq!(pick_method(None, true, true, None), Some(AuthMethod::Rest));
    assert_eq!(pick_method(None, false, true, None), Some(AuthMethod::Gh));
    assert_eq!(pick_method(None, false, false, None), None);
}

#[test]
fn no_auth_envelope_shape() {
    let v = no_auth();
    assert_eq!(v["ok"], false);
    assert_eq!(v["code"], "NO_AUTH");
}

#[test]
fn decided_requested_cli_or_gh_skips_probe() {
    // An explicit gh/cli request resolves to Gh with NO probing — this is
    // the perf fix's whole point: a configured CLI user never spawns
    // `gh auth status`.
    assert_eq!(decided_from_request(Some("gh"), None), DecidedAuth::Gh);
    assert_eq!(decided_from_request(Some("cli"), None), DecidedAuth::Gh);
    // The request wins even over a conflicting stored choice.
    assert_eq!(
        decided_from_request(Some("gh"), Some("oauth")),
        DecidedAuth::Gh
    );
}

#[test]
fn decided_requested_oauth_needs_link() {
    // oauth/link requests need the cheap keychain check (RestIfLinked),
    // never a gh spawn.
    assert_eq!(
        decided_from_request(Some("oauth"), None),
        DecidedAuth::RestIfLinked
    );
    assert_eq!(
        decided_from_request(Some("link"), Some("cli")),
        DecidedAuth::RestIfLinked
    );
}

#[test]
fn decided_stored_cli_skips_probe_oauth_needs_link() {
    // No request → fall back to the remembered choice.
    assert_eq!(decided_from_request(None, Some("cli")), DecidedAuth::Gh);
    assert_eq!(
        decided_from_request(None, Some("oauth")),
        DecidedAuth::RestIfLinked
    );
}

#[test]
fn decided_nothing_or_skip_needs_autodetect() {
    // Neither a request nor a usable stored choice → the full probe path.
    assert_eq!(decided_from_request(None, None), DecidedAuth::AutoDetect);
    // The onboarding "skip" sentinel is not a backend choice → auto-detect
    // (matches pick_method, which ignores unknown stored values).
    assert_eq!(
        decided_from_request(None, Some("skip")),
        DecidedAuth::AutoDetect
    );
    assert_eq!(
        decided_from_request(Some("nonsense"), Some("skip")),
        DecidedAuth::AutoDetect
    );
}

#[test]
fn auth_code_round_trips() {
    assert_eq!(
        code_to_auth(auth_to_code(AuthMethod::Gh)),
        Some(AuthMethod::Gh)
    );
    assert_eq!(
        code_to_auth(auth_to_code(AuthMethod::Rest)),
        Some(AuthMethod::Rest)
    );
    // Unknown codes decode to None (defensive — never cached by us).
    assert_eq!(code_to_auth(0), None);
    assert_eq!(code_to_auth(99), None);
}

#[test]
fn auth_failure_detected_from_codes() {
    // The REST `no_auth()` shape and the normalized tag both count.
    assert!(is_auth_failure(&json!({ "ok": false, "code": "NO_AUTH" })));
    assert!(is_auth_failure(
        &json!({ "ok": false, "code": "AUTH_FAILED" })
    ));
}

#[test]
fn auth_failure_detected_from_each_error_phrase() {
    // Every signature phrase must trip the detector (case-insensitively),
    // mixed into realistic backend error strings.
    let phrases = [
        "You are not logged in to any GitHub hosts.",
        "To get started with GitHub CLI, please run: gh auth login",
        "authentication failed for 'https://github.com/...'",
        "HTTP 401: Bad credentials (https://api.github.com/...)",
        "remote: HTTP 401 — token rejected",
        "pull view: 401 Unauthorized",
        "GraphQL: Resource not accessible, requires authentication",
        "fatal: could not read Username for 'https://github.com'",
        "Your token expired; sign in again.",
    ];
    for p in phrases {
        assert!(
            is_auth_failure(&json!({ "ok": false, "error": p })),
            "expected auth-failure for error: {p}"
        );
        // Same string upper-cased — the scan is case-insensitive.
        assert!(
            is_auth_failure(&json!({ "ok": false, "error": p.to_uppercase() })),
            "expected auth-failure for upper-cased error: {p}"
        );
    }
}

#[test]
fn transient_and_network_failures_are_not_auth() {
    // A timeout / dial error must NOT reset auth.
    assert!(!is_auth_failure(
        &json!({ "ok": false, "error": "dial tcp: i/o timeout" })
    ));
    // reqwest NETWORK fail shape.
    assert!(!is_auth_failure(
        &json!({ "ok": false, "code": "NETWORK", "error": "error sending request" })
    ));
    // A 403 rate-limit is auth-adjacent but NOT a stale-credential signal.
    assert!(!is_auth_failure(
        &json!({ "ok": false, "error": "HTTP 403: API rate limit exceeded" })
    ));
}

#[test]
fn merge_block_failure_is_not_auth() {
    // A blocked / conflicting merge is a real failure but not an auth one.
    assert!(!is_auth_failure(&json!({
        "ok": false,
        "code": "MERGE_BLOCKED",
        "error": "Pull request is not mergeable: merge conflict"
    })));
}

#[test]
fn success_is_never_auth_failure() {
    assert!(!is_auth_failure(&json!({ "ok": true })));
    // Even a success that happens to mention an auth word in some field.
    assert!(!is_auth_failure(
        &json!({ "ok": true, "error": "bad credentials" })
    ));
    // `noop` delete path (ok:true with a NO_AUTH code) is NOT a failure.
    assert!(!is_auth_failure(
        &json!({ "ok": true, "noop": true, "code": "NO_AUTH" })
    ));
}

#[test]
fn missing_fields_are_not_auth_failure() {
    // No `ok` at all → not a failure (we only act on explicit ok:false).
    assert!(!is_auth_failure(&json!({})));
    assert!(!is_auth_failure(&json!({ "error": "bad credentials" })));
    // ok:false but no recognizable code/error → not an auth failure.
    assert!(!is_auth_failure(&json!({ "ok": false })));
    assert!(!is_auth_failure(
        &json!({ "ok": false, "error": "something unrelated broke" })
    ));
    // Non-string error / code fields are ignored, not panicked on.
    assert!(!is_auth_failure(
        &json!({ "ok": false, "code": 401, "error": 42 })
    ));
}

#[test]
fn tag_and_reset_normalizes_code_on_auth_failure() {
    // A code-less auth failure (error-phrase only) gets tagged AUTH_FAILED.
    let tagged = tag_and_reset_on_auth_failure(json!({
        "ok": false,
        "error": "HTTP 401: Bad credentials"
    }));
    assert_eq!(tagged["code"], "AUTH_FAILED");
    assert_eq!(tagged["ok"], false);

    // An existing NO_AUTH code is preserved (already signals auth).
    let preserved = tag_and_reset_on_auth_failure(json!({ "ok": false, "code": "NO_AUTH" }));
    assert_eq!(preserved["code"], "NO_AUTH");

    // A transient failure is returned untouched — no `code` injected.
    let untouched = tag_and_reset_on_auth_failure(json!({ "ok": false, "error": "i/o timeout" }));
    assert_eq!(untouched.get("code"), None);

    // A success passes through unchanged.
    let ok = tag_and_reset_on_auth_failure(json!({ "ok": true, "prNumber": 7 }));
    assert_eq!(ok["ok"], true);
    assert_eq!(ok["prNumber"], 7);
}
