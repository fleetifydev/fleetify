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
//! A conversation is registered here too, for as long as an agent Fleetify
//! runs over ACP has it open: some listings name no process, and a first
//! turn's conversation is on no row yet. One the agent started is Fleetify's
//! own ([`SpawnedSession`]). One it resumed may be open in a terminal too
//! ([`ResumedSession`]). And while an agent is being started, it may have a
//! conversation that isn't known yet ([`SpawnedStart`]).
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
use std::ops::RangeInclusive;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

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

/// The moment a listing started, to ask afterwards what was registered at
/// any moment since ([`was_spawned_since`], [`was_session_spawned_since`],
/// [`resumed_since`], [`was_starting_since`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Since {
    pids: Moment,
    sessions: Moment,
    resumed: Moment,
    starts: Moment,
}

/// A moment in the life of one registry ([`Registered`]).
///
/// It is the number of releases that came before it. Registering, letting
/// go and taking this all happen under one lock, so a release comes either
/// before this moment or after it, however close the two are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Moment {
    releases: u64,
}

/// What [`Registered`] holds.
struct Registry<K> {
    /// The keys registered now, each with how many registrations hold it.
    held: BTreeMap<K, usize>,
    /// The keys whose last registration was dropped no longer than
    /// [`REMEMBERED_FOR`] ago, each with the latest such release.
    released: BTreeMap<K, Release>,
    /// How many releases there have been.
    releases: u64,
}

/// A drop of the last registration of a key.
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

/// A registry: the keys registered now, each with how many registrations
/// hold it, and the ones let go lately.
struct Registered<K> {
    registry: Mutex<Registry<K>>,
}

/// The registry of process ids.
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
type SpawnedPids = Registered<u32>;

impl<K: Ord> Registered<K> {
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
    fn lock(&self) -> MutexGuard<'_, Registry<K>> {
        self.registry.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn register(&self, key: K) {
        *self.lock().held.entry(key).or_insert(0) += 1;
    }

    /// Take back one registration of `key`. Nothing happens when it has
    /// none. When it was the last one, the key is remembered as let go now.
    fn unregister(&self, key: K) {
        self.unregister_at(key, Instant::now());
    }

    /// [`Self::unregister`], at `now`.
    fn unregister_at(&self, key: K, now: Instant) {
        let mut registry = self.lock();
        let Some(held) = registry.held.get_mut(&key) else {
            return;
        };
        *held -= 1;
        if *held > 0 {
            return;
        }
        registry.held.remove(&key);
        registry.releases += 1;
        let nth = registry.releases;
        // What is older than the window goes first, so the map never holds
        // more than the releases of the last `REMEMBERED_FOR`.
        registry
            .released
            .retain(|_, release| remembered(release, now));
        registry.released.insert(key, Release { nth, at: now });
    }

    /// Whether `key` is registered now.
    fn contains(&self, key: K) -> bool {
        self.lock().held.contains_key(&key)
    }

    /// This moment, for [`Self::held_since`].
    fn since_now(&self) -> Moment {
        Moment {
            releases: self.lock().releases,
        }
    }

    /// Whether `key` was registered at any moment since `since`: it is now,
    /// or its last registration was dropped after `since`, and no longer
    /// than [`REMEMBERED_FOR`] ago.
    fn held_since(&self, key: K, since: Moment) -> bool {
        self.held_since_at(key, since, Instant::now())
    }

    /// [`Self::held_since`], at `now`.
    fn held_since_at(&self, key: K, since: Moment, now: Instant) -> bool {
        let registry = self.lock();
        registry.held.contains_key(&key)
            || registry
                .released
                .get(&key)
                .is_some_and(|release| release.nth > since.releases && remembered(release, now))
    }

    /// Every key that was registered at any moment since `since`
    /// ([`Self::held_since`]), each with whether it is now.
    fn all_since(&self, since: Moment) -> Vec<(K, bool)>
    where
        K: Clone,
    {
        let now = Instant::now();
        let registry = self.lock();
        let held = registry.held.keys().map(|key| (key.clone(), true));
        let released = registry
            .released
            .iter()
            .filter(|(key, release)| {
                !registry.held.contains_key(*key)
                    && release.nth > since.releases
                    && remembered(release, now)
            })
            .map(|(key, _)| (key.clone(), false));
        held.chain(released).collect()
    }
}

/// Every `claude` process this process has started and not yet seen exit,
/// and the ones it saw exit lately.
static SPAWNED: SpawnedPids = SpawnedPids::new();

/// Every session an ACP agent of Fleetify's started and has open, by the id
/// the agent gave it, and the ones it had open lately. Outside this module a
/// registration is a [`SpawnedSession`], which takes itself back.
static SESSIONS: Registered<String> = Registered::new();

/// Every session an ACP agent of Fleetify's resumed and may hold, and the
/// ones it let go lately. Outside this module a registration is a
/// [`ResumedSession`], which takes itself back.
static RESUMED: Registered<Resumed> = Registered::new();

/// The providers of the ACP agents being started, and of those whose start
/// ended lately. Outside this module a registration is a [`SpawnedStart`],
/// which takes itself back.
static STARTS: Registered<&'static str> = Registered::new();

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
    Since {
        pids: SPAWNED.since_now(),
        sessions: SESSIONS.since_now(),
        resumed: RESUMED.since_now(),
        starts: STARTS.since_now(),
    }
}

/// Whether `pid` is a `claude` process Fleetify started that was registered
/// at any moment since `since`: one that runs, or one that has exited since
/// and was let go no longer than [`REMEMBERED_FOR`] ago.
pub fn was_spawned_since(pid: u32, since: Since) -> bool {
    SPAWNED.held_since(pid, since.pids)
}

/// Whether an ACP agent of Fleetify's had session `id` open, one it started
/// itself, at any moment since `since`: it has it now, or let it go since
/// and no longer than [`REMEMBERED_FOR`] ago.
pub fn was_session_spawned_since(id: &str, since: Since) -> bool {
    SESSIONS.held_since(id.to_string(), since.sessions)
}

/// The sessions ACP agents of Fleetify's resumed, and may have held at any
/// moment since `since` ([`ResumedSession`]). With each, when the agent came
/// to hold it: at some moment in that range, and it has held it ever since.
/// `None` when that isn't known, or the agent let go of it since `since`:
/// then the agent may hold it, and so may a terminal.
pub fn resumed_since(since: Since) -> BTreeMap<String, Option<RangeInclusive<SystemTime>>> {
    let mut sessions = BTreeMap::new();
    for (resumed, now) in RESUMED.all_since(since.resumed) {
        let holds = resumed
            .held_by
            .filter(|_| now)
            .map(|held_by| resumed.asked..=held_by);
        sessions
            .entry(resumed.id)
            .and_modify(|known| {
                if holds.is_none() {
                    *known = None;
                }
            })
            .or_insert(holds);
    }
    sessions
}

/// Whether an ACP agent of provider `tool` was being started by Fleetify at
/// any moment since `since` ([`SpawnedStart`]).
pub fn was_starting_since(tool: &'static str, since: Since) -> bool {
    STARTS.held_since(tool, since.starts)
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

/// The start of an ACP agent of Fleetify's, registered for as long as this
/// value lives. Make it before the agent's process is started, and hold it
/// until the session the agent opened is registered ([`SpawnedSession`],
/// [`ResumedSession`]), or its process is let go: an agent may hold the
/// session long before it says which it is.
#[must_use = "the start is unregistered as soon as this is dropped"]
pub struct SpawnedStart {
    tool: &'static str,
}

impl SpawnedStart {
    /// Register the start of an agent of provider `tool`.
    pub fn register(tool: &'static str) -> Self {
        STARTS.register(tool);
        Self { tool }
    }
}

impl Drop for SpawnedStart {
    fn drop(&mut self) {
        STARTS.unregister(self.tool);
    }
}

/// A session an ACP agent of Fleetify's started (`session/new`) and has
/// open, registered for as long as this value lives: a conversation of
/// Fleetify's own, which no terminal had before. Hold it until the agent's
/// process is let go, on every path: it unregisters when dropped.
#[must_use = "the session is unregistered as soon as this is dropped"]
pub struct SpawnedSession {
    id: String,
}

impl SpawnedSession {
    /// Register the session the agent calls `id`.
    pub fn register(id: &str) -> Self {
        SESSIONS.register(id.to_string());
        Self { id: id.to_string() }
    }
}

impl Drop for SpawnedSession {
    fn drop(&mut self) {
        SESSIONS.unregister(std::mem::take(&mut self.id));
    }
}

/// What [`RESUMED`] holds of a session.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Resumed {
    id: String,
    /// When the agent was asked for what may make it hold the session.
    asked: SystemTime,
    /// When it was found to hold it. `None` until then.
    held_by: Option<SystemTime>,
}

/// A session an ACP agent of Fleetify's resumed (`session/load`), of a
/// provider that lets one process at a time hold a session, and whose
/// listing doesn't say which (oh-my-pi). A terminal may hold the session as
/// the agent resumes it, and the agent holds it only once it writes to it,
/// if no one else does. From then on it does until its process ends.
///
/// Registered as one the agent may hold when it is made, which is to be
/// before the agent is asked to resume it, and by each [`Self::may_write`].
/// [`Self::settle`] says whether it does. Hold this until the agent's
/// process is let go, on every path: it unregisters when dropped.
pub struct ResumedSession {
    id: String,
    /// How it is registered now. `None` when the agent is known not to hold
    /// it.
    registered: Mutex<Option<Resumed>>,
}

impl ResumedSession {
    /// Register the session the agent is about to resume as `id`.
    #[must_use = "the session is unregistered as soon as this is dropped"]
    pub fn register(id: &str) -> Self {
        let session = Self {
            id: id.to_string(),
            registered: Mutex::new(None),
        };
        session.may_write();
        session
    }

    /// The id the agent calls the session.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The agent is about to be asked for what may make it write to the
    /// session, and so hold it: a turn, say.
    pub fn may_write(&self) {
        let mut registered = self.lock();
        if registered.is_none() {
            let resumed = Resumed {
                id: self.id.clone(),
                asked: SystemTime::now(),
                held_by: None,
            };
            RESUMED.register(resumed.clone());
            *registered = Some(resumed);
        }
    }

    /// Whether it isn't known if the agent holds the session.
    pub fn is_unsettled(&self) -> bool {
        self.lock()
            .as_ref()
            .is_some_and(|resumed| resumed.held_by.is_none())
    }

    /// The agent holds the session now, or it doesn't and isn't about to.
    /// Nothing happens unless that wasn't known.
    pub fn settle(&self, holds: bool) {
        let mut registered = self.lock();
        let Some(unsettled) = registered.take_if(|resumed| resumed.held_by.is_none()) else {
            return;
        };
        if holds {
            let held = Resumed {
                held_by: Some(SystemTime::now()),
                ..unsettled.clone()
            };
            RESUMED.register(held.clone());
            *registered = Some(held);
        }
        RESUMED.unregister(unsettled);
    }

    /// How it is registered. A panic while it was held leaves it as usable
    /// as before: nothing that changes it can panic halfway.
    fn lock(&self) -> MutexGuard<'_, Option<Resumed>> {
        self.registered.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Drop for ResumedSession {
    fn drop(&mut self) {
        if let Some(resumed) = self.lock().take() {
            RESUMED.unregister(resumed);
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
