//! The user's Fleetify cloud sign-in, for the backend's own calls to
//! fleetify.dev on the user's behalf (the Google connectors' token exchange
//! and refresh). The shell holds the sign-in; at startup it hands the
//! backend a source of the current access token, the same one the telemetry
//! socket uses. No source (a test harness, a no-auth dev run) means no
//! bearer, and such calls fail with a sign-in hint instead of being made.

use std::sync::OnceLock;

use super::telemetry::BearerSource;

fn source() -> &'static OnceLock<BearerSource> {
    static SOURCE: OnceLock<BearerSource> = OnceLock::new();
    &SOURCE
}

/// Install the bearer source. Only the first call counts.
pub fn set_bearer_source(src: BearerSource) {
    let _ = source().set(src);
}

/// The user's current Fleetify access token, or `None` when no one is
/// signed in or no source was installed.
pub async fn bearer() -> Option<String> {
    let src = source().get()?.clone();
    src().await
}
