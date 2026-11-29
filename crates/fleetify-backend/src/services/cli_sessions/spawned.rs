//! The `claude` processes Fleetify starts itself.
//!
//! Fleetify runs every Claude Code turn, and its helper runs (the memory
//! extraction, a compaction, a commit message), as `claude -p`. Claude Code
//! lists such a process like a session in a terminal for as long as it runs
//! (`claude agents --json`, checked against 2.1.332: `"kind":"interactive"`,
//! `"status":"busy"`, with its `pid`). Read as one, a turn of Fleetify's would
//! mark its own row as open in a terminal, and a helper run would get a row.
//!
//! So whoever starts `claude` for a turn or a helper run registers the
//! process here until it has exited, and the Claude adapter leaves a listed
//! entry with a registered pid out ([`super::claude`]).
//!
//! A `claude` the user starts in a terminal is never registered, one in
//! Fleetify's built-in terminal included: that is a terminal session.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

/// Process ids, each with how many registrations hold it.
///
/// A count, not a set: a pid is free again the moment its process is reaped,
/// and the next child may get it before the registration of the last one is
/// dropped. That drop must not take the new child out.
pub struct SpawnedPids {
    pids: Mutex<BTreeMap<u32, usize>>,
}

impl SpawnedPids {
    pub const fn new() -> Self {
        Self {
            pids: Mutex::new(BTreeMap::new()),
        }
    }

    /// The map. A panic while it was held leaves it as usable as before:
    /// every change to it is a single insert or remove.
    fn lock(&self) -> MutexGuard<'_, BTreeMap<u32, usize>> {
        self.pids.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn register(&self, pid: u32) {
        *self.lock().entry(pid).or_insert(0) += 1;
    }

    /// Take back one registration of `pid`. Nothing happens when it has
    /// none.
    pub fn unregister(&self, pid: u32) {
        let mut pids = self.lock();
        if let Some(held) = pids.get_mut(&pid) {
            *held -= 1;
            if *held == 0 {
                pids.remove(&pid);
            }
        }
    }

    pub fn contains(&self, pid: u32) -> bool {
        self.lock().contains_key(&pid)
    }
}

impl Default for SpawnedPids {
    fn default() -> Self {
        Self::new()
    }
}

/// Every `claude` process this process has started and not yet seen exit.
static SPAWNED: SpawnedPids = SpawnedPids::new();

/// Record that Fleetify started the `claude` process `pid`. Pair it with
/// [`unregister_spawned_pid`] once the process has exited, or hold a
/// [`SpawnedPid`] instead, which can't forget to.
pub fn register_spawned_pid(pid: u32) {
    SPAWNED.register(pid);
}

/// Take back one [`register_spawned_pid`] of `pid`.
pub fn unregister_spawned_pid(pid: u32) {
    SPAWNED.unregister(pid);
}

/// Whether `pid` is a `claude` process Fleetify started that is still
/// registered.
pub fn is_spawned_pid(pid: u32) -> bool {
    SPAWNED.contains(pid)
}

/// A `claude` process Fleetify started, registered for as long as this value
/// lives. Hold it until the child has exited, on every path: it unregisters
/// when dropped.
#[must_use = "the process is unregistered as soon as this is dropped"]
pub struct SpawnedPid {
    pid: Option<u32>,
}

impl SpawnedPid {
    /// Register a child that was just started. `pid` is what the child's
    /// handle reports (`tokio::process::Child::id`); `None`, for a child
    /// that has already been reaped, registers nothing.
    pub fn register(pid: Option<u32>) -> Self {
        if let Some(pid) = pid {
            register_spawned_pid(pid);
        }
        Self { pid }
    }
}

impl Drop for SpawnedPid {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            unregister_spawned_pid(pid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pids no process on any platform has, so a test that registers one
    /// with the process-wide registry can't hide another test's child. Each
    /// test takes its own.
    const NO_SUCH_PID: u32 = 4_100_000_000;

    #[test]
    fn a_pid_is_registered_until_it_is_unregistered() {
        let spawned = SpawnedPids::new();
        assert!(!spawned.contains(4242));

        spawned.register(4242);
        assert!(spawned.contains(4242));
        assert!(!spawned.contains(4243), "only the pid that was registered");

        spawned.unregister(4242);
        assert!(!spawned.contains(4242));
        // Taking back what isn't there changes nothing.
        spawned.unregister(4242);
        spawned.unregister(7);
        assert!(!spawned.contains(4242));
    }

    /// The kernel may hand a reaped child's pid to the next child before
    /// the first one's registration is dropped.
    #[test]
    fn a_pid_registered_twice_stays_until_both_registrations_are_gone() {
        let spawned = SpawnedPids::new();
        spawned.register(4242);
        spawned.register(4242);

        spawned.unregister(4242);
        assert!(spawned.contains(4242), "the second child still runs");
        spawned.unregister(4242);
        assert!(!spawned.contains(4242));
    }

    #[test]
    fn the_process_wide_registry_is_filled_and_emptied_by_pid() {
        let pid = NO_SUCH_PID + 1;
        assert!(!is_spawned_pid(pid));
        register_spawned_pid(pid);
        assert!(is_spawned_pid(pid));
        unregister_spawned_pid(pid);
        assert!(!is_spawned_pid(pid));
    }

    #[test]
    fn a_registration_lasts_as_long_as_its_guard() {
        let pid = NO_SUCH_PID + 2;
        {
            let _running = SpawnedPid::register(Some(pid));
            assert!(is_spawned_pid(pid));
        }
        assert!(!is_spawned_pid(pid), "dropped with the guard");

        // Dropped on an early return or a panic too: whatever ends the scope.
        let ended_early = std::panic::catch_unwind(|| {
            let _running = SpawnedPid::register(Some(pid));
            panic!("the turn failed");
        });
        assert!(ended_early.is_err());
        assert!(!is_spawned_pid(pid));

        // A child that was reaped before its pid could be read.
        drop(SpawnedPid::register(None));
    }
}
