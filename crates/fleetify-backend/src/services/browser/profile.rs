//! The throwaway Chromium profile each launch gets, and sweeping the ones
//! earlier runs left behind.

use super::*;

/// One launch's profile dir and the lock that marks it in use: a running
/// browser holds the lock on [`PROFILE_LOCK`], and the sweep at launch
/// removes only dirs whose lock it can take ([`sweep_stale_profiles`]).
/// Fields drop in order, so the lock is released before the dir goes.
pub(super) struct Profile {
    _lock: std::fs::File,
    dir: tempfile::TempDir,
}

impl Profile {
    pub(super) fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// The prefix of a profile dir's name in the temp dir.
pub(super) const PROFILE_PREFIX: &str = "fleetify-browser-";

/// The file in a profile dir whose lock marks it in use.
pub(super) const PROFILE_LOCK: &str = ".fleetify-lock";

/// How old a profile dir has to be before the sweep may remove it.
#[derive(Clone, Copy)]
pub(super) struct SweepAges {
    /// Any dir. A younger one may be another instance's, made a moment ago
    /// and not locked yet: it creates the dir, then the lock file, then
    /// takes the lock.
    pub(super) fresh: Duration,
    /// A dir without a lock file, left by an earlier version.
    pub(super) unlocked: Duration,
}

/// The ages the sweep at launch uses.
pub(super) const SWEEP_AGES: SweepAges = SweepAges {
    fresh: Duration::from_secs(60),
    unlocked: Duration::from_secs(24 * 60 * 60),
};

/// A new profile dir for one launch of the shared Chromium: a randomly named
/// directory in the temp dir, that this call creates, and on Unix readable
/// by this user alone (0700), holding only its locked [`PROFILE_LOCK`]. An
/// existing directory is never reused. chromiumoxide's default, a fixed
/// `temp/chromiumoxide-runner`, keeps a `SingletonLock` from a hard-killed
/// Chrome that aborts every later launch ("Failed to create a
/// ProcessSingleton"); a new dir starts clean.
pub(super) fn new_profile_dir() -> std::io::Result<Profile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(PROFILE_PREFIX);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir()?;
    let lock = std::fs::File::create(dir.path().join(PROFILE_LOCK))?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::Error(e) => e,
        std::fs::TryLockError::WouldBlock => std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "the new profile dir's lock is taken",
        ),
    })?;
    // A launch that stalled between creating the lock file and locking it can
    // find that a sweep took the directory as stale and removed it; the lock
    // then holds an unlinked file. Refuse the launch rather than start Chrome
    // in a directory that is gone.
    if !dir.path().join(PROFILE_LOCK).is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the new profile dir was removed before it was locked",
        ));
    }
    Ok(Profile { _lock: lock, dir })
}

/// Removes this user's profile dirs that no running browser holds, left by
/// a crash or a kill: each `fleetify-browser-*` directory in `root` older
/// than `ages.fresh` whose lock file this call can lock, or that has no lock
/// file and is older than `ages.unlocked`. A symlink is never followed or
/// removed, a directory another user owns is left (on Windows the temp dir
/// is the user's own), and `keep`, this launch's dir, stays. Best-effort:
/// whatever it can't read or remove is left as it is.
pub(super) fn sweep_stale_profiles(root: &Path, keep: &Path, ages: SweepAges) {
    let Ok(mine) = std::fs::metadata(keep) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let named = entry
            .file_name()
            .to_string_lossy()
            .starts_with(PROFILE_PREFIX);
        if !named || path == keep {
            continue;
        }
        // symlink_metadata: a symlink is a symlink here, not its target.
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_dir() || !same_owner(&meta, &mine) {
            continue;
        }
        if profile_is_stale(&path, &meta, ages) {
            // Held while the dir goes, so a launcher that takes its lock
            // after the probe above finds the dir gone, not half removed.
            let _held = match std::fs::File::open(path.join(PROFILE_LOCK)) {
                Ok(lock) if lock.try_lock().is_ok() => Some(lock),
                Ok(_) => continue,
                Err(_) => None,
            };
            if let Err(e) = std::fs::remove_dir_all(&path) {
                tracing::debug!(target: "browser", "couldn't remove a stale profile dir: {e}");
            }
        }
    }
}

/// Whether no browser holds the profile dir at `dir`: it is older than
/// `ages.fresh`, and its lock file can be locked, or it has none and is
/// older than `ages.unlocked`. A dir whose age can't be read is left.
fn profile_is_stale(dir: &Path, meta: &std::fs::Metadata, ages: SweepAges) -> bool {
    let Some(age) = meta
        .modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
    else {
        return false;
    };
    if age < ages.fresh {
        return false;
    }
    match std::fs::File::open(dir.join(PROFILE_LOCK)) {
        Ok(lock) => lock.try_lock().is_ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => age >= ages.unlocked,
        Err(_) => false,
    }
}

/// Whether two files have the same owner. On Windows the temp dir is the
/// user's own, so every entry in it counts as theirs.
fn same_owner(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        a.uid() == b.uid()
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}
