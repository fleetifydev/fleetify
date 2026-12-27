//! The tokio runtime background work runs on.
//!
//! A service that starts work and doesn't wait for it spawns it on the app's
//! own runtime, not on whichever one the caller happens to be on.

use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

static HANDLE: OnceLock<Handle> = OnceLock::new();

/// Names the app's runtime. Call it once, before any service starts work; later
/// calls change nothing.
pub fn set_handle(handle: Handle) {
    let _ = HANDLE.set(handle);
}

/// Spawns `work` on the app's runtime, or on the caller's when the app named
/// none.
///
/// # Panics
///
/// When the app named no runtime and the caller isn't on one.
pub fn spawn<F>(work: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    match HANDLE.get() {
        Some(handle) => handle.spawn(work),
        None => tokio::spawn(work),
    }
}
