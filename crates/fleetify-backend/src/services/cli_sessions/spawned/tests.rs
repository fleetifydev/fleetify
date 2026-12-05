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
