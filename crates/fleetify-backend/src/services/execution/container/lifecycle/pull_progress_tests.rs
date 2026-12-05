use super::is_layer_id;

/// Verbatim non-TTY output from a live `docker pull alpine:3.19`. The
/// parser is written against this, not against a guess at the format.
const REAL_PULL_OUTPUT: &str = "\
3.19: Pulling from library/alpine
17a39c0ba978: Pulling fs layer
fd18d7b2aa35: Download complete
ef1614f30685: Download complete
17a39c0ba978: Download complete
17a39c0ba978: Pull complete
Digest: sha256:6baf43584bcb78f2e5847d1de515f23499913ac9f12bdf834811a3145eb11ca1
Status: Downloaded newer image for alpine:3.19
docker.io/library/alpine:3.19";

/// The tag header, `Digest:` and `Status:` all match `<x>: <y>` but are
/// not layers. Counting them inflated the denominator, so a one-layer
/// image reported 1/4 and the bar never reached 100%.
#[test]
fn only_real_layer_ids_count_toward_progress() {
    let mut layers = std::collections::HashSet::new();
    let mut done = std::collections::HashSet::new();
    for line in REAL_PULL_OUTPUT.lines() {
        let Some((id, state)) = line.split_once(": ") else {
            continue;
        };
        let id = id.trim();
        if !is_layer_id(id) {
            continue;
        }
        layers.insert(id.to_string());
        if state.trim().starts_with("Pull complete") || state.trim().starts_with("Already exists") {
            done.insert(id.to_string());
        }
    }
    assert_eq!(layers.len(), 3, "layers found: {layers:?}");
    assert_eq!(done.len(), 1, "completed: {done:?}");
    assert!(!layers.contains("3.19"), "the tag header is not a layer");
    assert!(!layers.contains("Digest"), "Digest: is not a layer");
    assert!(!layers.contains("Status"), "Status: is not a layer");
}

#[test]
fn layer_ids_are_twelve_lowercase_hex_characters() {
    assert!(is_layer_id("17a39c0ba978"));
    assert!(is_layer_id("fd18d7b2aa35"));
    assert!(!is_layer_id("3.19"));
    assert!(!is_layer_id("Digest"));
    assert!(!is_layer_id("Status"));
    // Too short, too long, and uppercase hex (docker prints lowercase).
    assert!(!is_layer_id("17a39c0ba97"));
    assert!(!is_layer_id("17a39c0ba9780"));
    assert!(!is_layer_id("17A39C0BA978"));
}
