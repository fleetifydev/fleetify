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

    /// R46: `claude agents` may read what is open while a process of
    /// Fleetify's runs, and the process may be reaped and its registration
    /// dropped before the output is read. The listing counts every pid that
    /// was registered at any moment while it ran.
    #[test]
    fn a_pid_counts_for_a_listing_that_ran_while_it_was_registered() {
        let spawned = SpawnedPids::new();

        // Registered when the listing starts, released before it is read.
        spawned.register(4242);
        let listing = spawned.since_now();
        spawned.unregister(4242);
        assert!(!spawned.contains(4242), "no longer registered");
        assert!(spawned.held_since(4242, listing));

        // Registered and released while the listing runs.
        let listing = spawned.since_now();
        spawned.register(4343);
        spawned.unregister(4343);
        assert!(spawned.held_since(4343, listing));

        // Registered while the listing runs, and still.
        spawned.register(4444);
        assert!(spawned.held_since(4444, listing));

        // Never registered.
        assert!(!spawned.held_since(4545, listing));
    }

    /// A listing that starts after a process was released doesn't count
    /// it: by then the kernel may have given its pid to another process,
    /// one of the user's.
    #[test]
    fn a_pid_released_before_a_listing_starts_does_not_count_for_it() {
        let spawned = SpawnedPids::new();
        spawned.register(4242);
        spawned.unregister(4242);

        let listing = spawned.since_now();
        assert!(!spawned.held_since(4242, listing));

        // The next child of Fleetify's got the pid: that one counts.
        spawned.register(4242);
        assert!(spawned.held_since(4242, listing));
    }

    /// R46: a released pid is remembered for [`REMEMBERED_FOR`], and no
    /// longer. Then it takes no room either.
    #[test]
    fn a_released_pid_is_forgotten_once_it_was_released_longer_ago_than_the_window() {
        let spawned = SpawnedPids::new();
        let listing = spawned.since_now();
        let released = Instant::now();
        spawned.register(4242);
        spawned.unregister_at(4242, released);

        let just_in_time = released + REMEMBERED_FOR - Duration::from_millis(1);
        assert!(spawned.held_since_at(4242, listing, just_in_time));
        assert!(
            !spawned.held_since_at(4242, listing, released + REMEMBERED_FOR),
            "released longer ago than the window: no longer Fleetify's"
        );

        // The next release lets it go.
        spawned.register(4343);
        spawned.unregister_at(4343, released + REMEMBERED_FOR);
        let remembered: Vec<u32> = spawned.lock().released.keys().copied().collect();
        assert_eq!(remembered, [4343]);
    }

    #[test]
    fn the_process_wide_registry_answers_for_a_listing_what_was_registered_while_it_ran() {
        let pid = NO_SUCH_PID + 3;
        let listing = since_now();
        drop(SpawnedPid::register(Some(pid)));

        assert!(!is_spawned_pid(pid));
        assert!(was_spawned_since(pid, listing));
        assert!(
            !was_spawned_since(pid, since_now()),
            "a listing started since"
        );
    }

    /// The variables of `cmd` it removes from what the child inherits.
    fn removed_env(cmd: &tokio::process::Command) -> Vec<String> {
        cmd.as_std()
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect()
    }

    /// R47: a `claude` Fleetify starts inherits nothing that says it runs
    /// inside a Claude Code session, whatever Fleetify itself runs in.
    #[test]
    fn a_command_cleared_of_the_session_env_passes_none_of_it_on() {
        let mut cmd = fleetify_core::process::tokio_command("claude");
        cmd.env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9");

        clear_session_env(&mut cmd);

        let mut removed = removed_env(&cmd);
        removed.sort();
        // Every command Fleetify builds also drops the internal secret.
        assert_eq!(
            removed,
            [
                "CLAUDECODE",
                "CLAUDE_CODE_ENTRYPOINT",
                fleetify_core::process::INTERNAL_SECRET_ENV
            ]
        );
        // What the command sets itself stays.
        assert!(cmd
            .as_std()
            .get_envs()
            .any(|(key, value)| key == "ANTHROPIC_BASE_URL" && value.is_some()));
    }
}
