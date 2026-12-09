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
//! Another provider's CLI that a listing names by its process is registered
//! the same way, by the bridge that starts it: `grok agent stdio`, for a
//! session or a model probe. Its adapter leaves such an entry out too
//! (`own::leave_out`).
//!
//! A `claude` the user starts in a terminal is never registered, one in
//! Fleetify's built-in terminal included: that is a terminal session.
//!
//! A listing is read a moment after `claude agents` looked at what was
//! open, up to that listing's timeout later, and a turn can end in between:
//! its CLI is reaped and taken out of here. So a pid that was let go is
//! remembered for a while ([`REMEMBERED_FOR`]), and the adapter asks
//! whether a listed pid was registered at any moment since its listing
//! started ([`was_spawned_since`]), not only whether it is now.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a pid is remembered after its last registration was dropped,
/// for the listings that were already running then ([`was_spawned_since`]).
///
/// A listing that starts after the drop doesn't count the pid, however
/// recent the drop: by then the pid may be another process's. So this only
/// has to outlast one listing. `claude agents` gets 8 s before its account
/// counts as unknown (`LIST_TIMEOUT` in [`super::claude`]), and the listing
/// loop runs every 5 s unless set otherwise; a minute is well past the two
/// together, and a pid takes a few bytes.
pub const REMEMBERED_FOR: Duration = Duration::from_secs(60);

/// The moment a listing started, to ask afterwards which pids were
/// registered at any moment since ([`was_spawned_since`]).
///
/// It is the number of releases that came before it. Registering, letting
/// go and taking this all happen under one lock, so a release comes either
/// before this moment or after it, however close the two are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Since {
    releases: u64,
}

/// What [`SpawnedPids`] holds.
struct Registry {
    /// The pids registered now, each with how many registrations hold it.
    held: BTreeMap<u32, usize>,
    /// The pids whose last registration was dropped no longer than
    /// [`REMEMBERED_FOR`] ago, each with the latest such release.
    released: BTreeMap<u32, Release>,
    /// How many releases there have been.
    releases: u64,
}

/// A drop of the last registration of a pid.
struct Release {
    /// Which release it was, counting from 1.
    nth: u64,
    /// When it happened.
    at: Instant,
}

/// Whether `release` happened no longer than [`REMEMBERED_FOR`] before
/// `now`.
fn remembered(release: &Release, now: Instant) -> bool {
    now.saturating_duration_since(release.at) < REMEMBERED_FOR
}

/// The registry: the process ids registered now, each with how many
/// registrations hold it, and the ones let go lately.
///
/// A count, not a set: a pid is free again the moment its process is reaped,
/// and the next child may get it before the registration of the last one is
/// dropped. That drop must not take the new child out.
///
/// Private, like the functions that register and unregister one pid: a
/// registration nothing takes back would keep its pid Fleetify's for good,
/// and once the OS gives that pid to a `claude` in one of the user's
/// terminals, that session would drop out of the listing. Outside this
/// module a registration is a [`SpawnedPid`], which takes itself back.
struct SpawnedPids {
    registry: Mutex<Registry>,
}

impl SpawnedPids {
    const fn new() -> Self {
        Self {
            registry: Mutex::new(Registry {
                held: BTreeMap::new(),
                released: BTreeMap::new(),
                releases: 0,
            }),
        }
    }

    /// The registry. A panic while it was held leaves it as usable as
    /// before: nothing that changes it can panic halfway.
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn register(&self, pid: u32) {
        *self.lock().held.entry(pid).or_insert(0) += 1;
    }

    /// Take back one registration of `pid`. Nothing happens when it has
    /// none. When it was the last one, the pid is remembered as let go now.
    fn unregister(&self, pid: u32) {
        self.unregister_at(pid, Instant::now());
    }

    /// [`Self::unregister`], at `now`.
    fn unregister_at(&self, pid: u32, now: Instant) {
        let mut registry = self.lock();
        let Some(held) = registry.held.get_mut(&pid) else {
            return;
        };
        *held -= 1;
        if *held > 0 {
            return;
        }
        registry.held.remove(&pid);
        registry.releases += 1;
        let nth = registry.releases;
        // What is older than the window goes first, so the map never holds
        // more than the releases of the last `REMEMBERED_FOR`.
        registry
            .released
            .retain(|_, release| remembered(release, now));
        registry.released.insert(pid, Release { nth, at: now });
    }

    /// Whether `pid` is registered now.
    fn contains(&self, pid: u32) -> bool {
        self.lock().held.contains_key(&pid)
    }

    /// This moment, for [`Self::held_since`].
    fn since_now(&self) -> Since {
        Since {
            releases: self.lock().releases,
        }
    }

    /// Whether `pid` was registered at any moment since `since`: it is now,
    /// or its last registration was dropped after `since`, and no longer
    /// than [`REMEMBERED_FOR`] ago.
    fn held_since(&self, pid: u32, since: Since) -> bool {
        self.held_since_at(pid, since, Instant::now())
    }

    /// [`Self::held_since`], at `now`.
    fn held_since_at(&self, pid: u32, since: Since, now: Instant) -> bool {
        let registry = self.lock();
        registry.held.contains_key(&pid)
            || registry
                .released
                .get(&pid)
                .is_some_and(|release| release.nth > since.releases && remembered(release, now))
    }
}

/// Every `claude` process this process has started and not yet seen exit,
/// and the ones it saw exit lately.
static SPAWNED: SpawnedPids = SpawnedPids::new();

/// Record that Fleetify started the `claude` process `pid`, until
/// [`unregister_spawned_pid`] takes it back. Only [`SpawnedPid`] calls the
/// two, so that nothing can register a pid and forget it.
fn register_spawned_pid(pid: u32) {
    SPAWNED.register(pid);
}

/// Take back one [`register_spawned_pid`] of `pid`.
fn unregister_spawned_pid(pid: u32) {
    SPAWNED.unregister(pid);
}

/// Whether `pid` is a `claude` process Fleetify started that is still
/// registered.
pub fn is_spawned_pid(pid: u32) -> bool {
    SPAWNED.contains(pid)
}

/// This moment, as the start of a listing: take it before `claude agents`
/// is started, and ask [`was_spawned_since`] about the pids it lists.
pub fn since_now() -> Since {
    SPAWNED.since_now()
}

/// Whether `pid` is a `claude` process Fleetify started that was registered
/// at any moment since `since`: one that runs, or one that has exited since
/// and was let go no longer than [`REMEMBERED_FOR`] ago.
pub fn was_spawned_since(pid: u32, since: Since) -> bool {
    SPAWNED.held_since(pid, since)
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

/// What a Claude Code session sets in the environment of the processes it
/// starts: `CLAUDE_CODE_ENTRYPOINT`, how its own CLI was started (`cli`
/// from a terminal), and `CLAUDECODE` (`1`).
pub const SESSION_ENV: [&str; 2] = ["CLAUDE_CODE_ENTRYPOINT", "CLAUDECODE"];

/// Take [`SESSION_ENV`] out of what `cmd` passes on to the `claude` it
/// starts. Whoever starts `claude` for a turn or a helper run calls it.
///
/// Fleetify may itself run inside a Claude Code session: started from the
/// terminal of one, or by an agent. A `claude -p` that inherits the
/// session's entrypoint stamps its transcript with it (`"entrypoint":"cli"`)
/// in place of its own (`"sdk-cli"`), and so reads as a session someone
/// runs in a terminal. Where the listing can't tell the run by its pid (a
/// launcher shim that starts the CLI as its child), that stamp is what
/// keeps a helper run, which no row has, from getting one
/// ([`super::claude::is_interactive`]).
pub fn clear_session_env(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    for var in SESSION_ENV {
        cmd.env_remove(var);
    }
    cmd
}

#[cfg(test)]
mod tests;
