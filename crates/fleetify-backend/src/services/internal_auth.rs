//! The loopback secret that `/api/internal/*` checks, and the backend URL it
//! is sent to.
//!
//! Both live in this process's memory. Neither goes in the process
//! environment: every child the app starts (agent CLIs, the terminal,
//! `run_command` shells, git) would inherit it, and `std::env::set_var`
//! after other threads exist races their `getenv`. The fleet sidecars get
//! both values by name in their own environment ([`sidecar_env`]), and the
//! app's shell, which embeds this backend, reads them through these
//! functions.

use std::sync::OnceLock;

use parking_lot::RwLock;

pub use fleetify_core::process::INTERNAL_SECRET_ENV;

/// The variable a sidecar reads the backend's URL from.
pub const BACKEND_URL_ENV: &str = "FLEETIFY_BACKEND_URL";

/// The variable a sidecar reads its session id from.
pub const SESSION_ID_ENV: &str = "FLEETIFY_SESSION_ID";

/// Where the backend listens until [`set_bound_port`] says otherwise, as the
/// sidecars also assume when they get no URL.
pub const DEFAULT_BACKEND_URL: &str = "http://127.0.0.1:8765";

static SECRET: OnceLock<String> = OnceLock::new();
static SHELL_SECRET: OnceLock<String> = OnceLock::new();
static BOUND_URL: RwLock<Option<String>> = RwLock::new(None);

/// The internal secret the fleet sidecars and the permission server
/// present: 32 random bytes, hex-encoded, made on first use and the same
/// for the rest of the process.
pub fn internal_secret() -> &'static str {
    SECRET.get_or_init(random_secret)
}

/// The secret for the routes only the app's shell calls (router and
/// provider key reloads, the health warm-up, the account list). Made like
/// [`internal_secret`] but separately, and never handed to a sidecar or
/// written to any agent's config, so a process holding the sidecar secret
/// can't swap the user's keys or gateways.
pub fn shell_secret() -> &'static str {
    SHELL_SECRET.get_or_init(random_secret)
}

fn random_secret() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let mut s = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// The URL the sidecars, the permission server and the MCP OAuth callback
/// use to reach this backend: the loopback port it bound. An inherited
/// `FLEETIFY_BACKEND_URL` is never read, so the secret only ever goes to
/// this process.
pub fn backend_url() -> String {
    BOUND_URL
        .read()
        .clone()
        .unwrap_or_else(|| DEFAULT_BACKEND_URL.to_string())
}

/// Record the port `serve()` bound. The last bind wins, so a test process
/// that starts several servers talks to the newest.
pub(crate) fn set_bound_port(port: u16) {
    *BOUND_URL.write() = Some(bound_url(port));
}

fn bound_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// The environment a fleet sidecar is started with: its session, the
/// backend's URL and the internal secret.
pub fn sidecar_env(session_id: &str) -> [(&'static str, String); 3] {
    [
        (SESSION_ID_ENV, session_id.to_string()),
        (INTERNAL_SECRET_ENV, internal_secret().to_string()),
        (BACKEND_URL_ENV, backend_url()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secret_is_random_hex_and_stable() {
        let s = internal_secret();
        assert_eq!(s.len(), 64);
        assert!(s.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(internal_secret(), s);
    }

    #[test]
    fn the_shell_secret_is_its_own() {
        assert_eq!(shell_secret().len(), 64);
        assert_ne!(shell_secret(), internal_secret());
        assert!(!sidecar_env("s").iter().any(|(_, v)| v == shell_secret()));
    }

    #[test]
    fn the_url_is_the_loopback_port() {
        assert_eq!(bound_url(8862), "http://127.0.0.1:8862");
    }

    #[test]
    fn the_sidecar_env_names_all_three() {
        let env = sidecar_env("s1");
        assert_eq!(env[0], (SESSION_ID_ENV, "s1".to_string()));
        assert_eq!(env[1], (INTERNAL_SECRET_ENV, internal_secret().to_string()));
        assert_eq!(env[2].0, BACKEND_URL_ENV);
    }
}
