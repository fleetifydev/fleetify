//! Fleetify's attribution: the commit trailer and the PR footer.

// ── Fleetify attribution helpers ─────────────────────────────────
// `enabled` is the user's Settings → General → Attribution choice (config
// key `gitAttribution`, on by default), read once per IPC command. When it is
// off, both helpers return the trimmed input unchanged.
const FLEETIFY_CO_AUTHOR: &str = "Co-Authored-By: Fleetify <noreply@fleetify.dev>";
const FLEETIFY_PR_FOOTER: &str = "\n\n---\nCreated with [Fleetify](https://fleetify.dev)";

/// True when `message` already has a `Co-Authored-By: Fleetify <…>` trailer,
/// matched case-insensitively on the key and name whatever the address, so a
/// commit never credits Fleetify twice.
fn has_fleetify_co_author(message: &str) -> bool {
    message.lines().any(|line| {
        line.trim_start()
            .to_ascii_lowercase()
            .strip_prefix("co-authored-by:")
            .is_some_and(|rest| rest.trim_start().starts_with("fleetify <"))
    })
}

pub(super) fn with_fleetify_trailer(message: &str, enabled: bool) -> String {
    let trimmed = message.trim_end();
    if !enabled || has_fleetify_co_author(trimmed) {
        return trimmed.to_string();
    }
    format!("{trimmed}\n\n{FLEETIFY_CO_AUTHOR}")
}

pub(super) fn with_fleetify_footer(body: &str, enabled: bool) -> String {
    let trimmed = body.trim_end();
    if !enabled || trimmed.contains("fleetify.dev") || trimmed.contains("github.com/fleetifyai") {
        return trimmed.to_string();
    }
    format!("{trimmed}{FLEETIFY_PR_FOOTER}")
}
