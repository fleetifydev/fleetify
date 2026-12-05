use super::pull_error_hint;

/// The live case: typesense/typesense exists with 1300+ tags and no
/// `latest`. Docker's "not found" reads as "no such image"; the hint
/// names the actual problem — the implied tag.
#[test]
fn a_tagless_not_found_gets_the_latest_tag_hint() {
    let hint = pull_error_hint(
        "typesense/typesense",
        "docker.io/typesense/typesense:latest: not found",
    )
    .expect("should hint");
    assert!(hint.contains("typesense/typesense:latest"), "{hint}");
    assert!(hint.contains("versioned tags"), "{hint}");
    assert!(!hint.contains("  "), "double spaces leaked into: {hint}");
}

/// An explicit tag failing really does mean what docker said.
#[test]
fn an_explicit_tag_gets_no_hint() {
    assert!(pull_error_hint(
        "typesense/typesense:99.9",
        "typesense/typesense:99.9: not found"
    )
    .is_none());
}

/// A registry PORT is not a tag: `host:5000/img` still implies latest.
#[test]
fn a_registry_port_is_not_mistaken_for_a_tag() {
    assert!(pull_error_hint(
        "registry.local:5000/team/img",
        "registry.local:5000/team/img:latest: not found"
    )
    .is_some());
}

/// Other failures (auth, network) keep their own message unpolluted.
#[test]
fn non_not_found_errors_get_no_hint() {
    assert!(pull_error_hint("busybox", "unauthorized: authentication required").is_none());
}
