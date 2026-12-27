//! The tunnel's end on this machine: the loopback listener an agent on a
//! server reaches Fleetify's MCP routes through, over the connection's
//! reverse forward (`RemoteManager::forward_remote`).
//!
//! The listener (`routers::remote_tunnel`) serves only the per-session,
//! token-checked routes: the permission server with [`permission_token`],
//! and each attached server's tools with its server token. The process-wide
//! internal secret never leaves the machine: both tokens are derived from
//! it and name one session.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU16, Ordering};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// The listener's port; 0 while there is none.
static PORT: AtomicU16 = AtomicU16::new(0);

/// Records the port the tunnel listener bound.
pub fn set_port(port: u16) {
    PORT.store(port, Ordering::SeqCst);
}

/// The tunnel listener's port, once it is listening.
pub fn port() -> Option<u16> {
    match PORT.load(Ordering::SeqCst) {
        0 => None,
        port => Some(port),
    }
}

/// The bearer token of session `session_id`'s permission server on the
/// tunnel: the lowercase hex of HMAC-SHA256(`secret`,
/// `"permission|{session_id}"`).
pub fn permission_token(secret: &str, session_id: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(b"permission|");
    mac.update(session_id.as_bytes());
    let digest = mac.finalize().into_bytes();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}
