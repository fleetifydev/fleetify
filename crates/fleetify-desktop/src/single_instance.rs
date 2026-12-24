//! One app per Fleetify home.
//!
//! The backend marks the turns in flight as interrupted as it opens the
//! database, before it binds its port, so a second app on the same home would
//! cut off the first one's turns. An app takes the home's lock before it
//! starts the backend; one that finds it taken must not start it.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

/// The lock's file in the home. It stays there; only the lock on it counts.
const LOCK_FILE: &str = "app.lock";

/// A home held by this process, until it is dropped or the process ends,
/// however it ends.
#[derive(Debug)]
pub struct HomeLock(#[allow(dead_code)] File);

/// Why a home couldn't be held.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("Fleetify is already running")]
    Held,
    #[error("couldn't lock Fleetify's folder: {0}")]
    Io(#[from] io::Error),
}

/// Holds `home` (`fleetify_core::fleetify_home`) for this process, creating
/// it if it isn't there.
pub fn lock_home(home: &Path) -> Result<HomeLock, LockError> {
    fleetify_core::private_fs::ensure_private_dir(home)?;
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(HomeLock(file)),
        Err(TryLockError::WouldBlock) => Err(LockError::Held),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}
