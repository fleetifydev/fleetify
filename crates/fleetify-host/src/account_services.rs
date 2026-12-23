//! What runs for the account signed in to the app: this install's record in
//! Settings → Devices, and the dashboard sync's connection.

use std::sync::Arc;

use fleetify_backend::services::cloud_auth;
use fleetify_backend::services::telemetry::{self, BearerSource};
use fleetify_desktop::{account_devices, auth, runtime};

/// Starts them. `FLEETIFY_NOAUTH=1` has only a placeholder token, nothing the
/// cloud would accept, so then nothing starts.
pub fn start() {
    if auth::is_no_auth() {
        return;
    }
    // Settings → Devices: report this install to the account at start and
    // every 15 minutes, whether or not dashboard sync is on.
    runtime::spawn(account_devices::run_report_loop());
    // A remote sign-out the cloud signals over the telemetry socket (close
    // 4401) takes the app to its sign-in screen once the cloud also refuses a
    // refresh.
    telemetry::set_signed_out_hook(Arc::new(|| {
        runtime::spawn(account_devices::on_remote_sign_out());
    }));
    // Telemetry WS client → fleetify.dev. The bearer is asked for on each
    // attempt, so a refresh meanwhile is picked up at the next reconnect.
    // Idles (no bearer, no socket) while cloud sync is off.
    let source: BearerSource = Arc::new(|| Box::pin(access_token(false)));
    // The backend's own calls to fleetify.dev for the user (the Google
    // connectors' token exchange) use the same source.
    cloud_auth::set_bearer_source(source.clone());
    runtime::spawn(telemetry::run_ws_client_loop(source));
}

/// The signed-in user's access token, refreshed when it has expired, or
/// whatever its age with `force`. `None` when nobody is signed in or the
/// refresh failed.
pub(crate) async fn access_token(force: bool) -> Option<String> {
    auth::get_access_token(force)
        .await?
        .get("token")?
        .as_str()
        .map(String::from)
}
