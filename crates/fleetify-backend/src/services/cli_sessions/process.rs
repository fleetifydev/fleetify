//! The processes a provider's own files name: whether one still runs as the
//! process that was written down ([`started_by`]).
//!
//! A pid alone says little. The process may have ended without taking its
//! entry away, and the system may have given its number to another since.
//! A provider that writes down its process also says when (a session's
//! opening, a service's registration), so a pid counts as that process
//! only while a process with that number runs that started no later than
//! that.

use std::time::{Duration, SystemTime};

/// How far a process's start may lie after the moment it is checked
/// against. Linux reads the start to the second, and the two moments come
/// from clocks read apart.
const SLACK: Duration = Duration::from_secs(2);

/// Whether process `pid` runs and started no later than `at`, give or take
/// [`SLACK`]: the process that wrote its pid down at `at`, not one that got
/// the number since. False for a pid that can't be one, and wherever the
/// start of a process can't be read.
pub(super) fn started_by(pid: i64, at: SystemTime) -> bool {
    let Some(pid) = u32::try_from(pid).ok().filter(|&pid| pid != 0) else {
        return false;
    };
    start_time(pid).is_some_and(|started| started <= at + SLACK)
}

/// When process `pid` started. `None` when no such process runs, or its
/// start can't be read.
///
/// On Linux, from its line in `/proc/<pid>/stat`: field 22 is the start in
/// clock ticks since the system booted, and `/proc/stat` says when that
/// was (`btime`).
#[cfg(target_os = "linux")]
fn start_time(pid: u32) -> Option<SystemTime> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 2 is the process's name in parentheses, which may hold spaces
    // and parentheses itself: the fields are counted after the last `)`,
    // where field 3 comes first.
    let after_name = &stat[stat.rfind(')')? + 1..];
    let ticks: u64 = after_name.split_whitespace().nth(19)?.parse().ok()?;
    // SAFETY: `sysconf` takes a plain integer and touches none of our memory.
    let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let per_second = u64::try_from(per_second).ok().filter(|&t| t > 0)?;
    let booted: u64 = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    let since_boot = Duration::from_millis(ticks.saturating_mul(1000) / per_second);
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(booted) + since_boot)
}

/// On macOS, from the process's BSD information (`proc_pidinfo`), which
/// holds its start to the microsecond.
#[cfg(target_os = "macos")]
fn start_time(pid: u32) -> Option<SystemTime> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    // SAFETY: the buffer is a `proc_bsdinfo`, and `size` is its size, which
    // is all `proc_pidinfo` writes for this flavor.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: it was zeroed, a valid `proc_bsdinfo` (plain integers and
    // byte arrays), and `proc_pidinfo` filled all of it.
    let info = unsafe { info.assume_init() };
    Some(
        SystemTime::UNIX_EPOCH
            + Duration::from_secs(info.pbi_start_tvsec)
            + Duration::from_micros(info.pbi_start_tvusec),
    )
}

/// On Windows, from the creation time `GetProcessTimes` gives, for a
/// process that hasn't exited.
#[cfg(windows)]
fn start_time(pid: u32) -> Option<SystemTime> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// What `GetExitCodeProcess` says of a process that still runs.
    const STILL_ACTIVE: u32 = 259;
    /// Seconds from 1601-01-01, where Windows counts time from, to 1970.
    const TO_UNIX_EPOCH: u64 = 11_644_473_600;

    // SAFETY: plain values in; a null handle when there is no such process
    // or it may not be asked, which is checked before any use.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let mut exit_code = 0u32;
    // SAFETY: `handle` is open, and every pointer is to a local of the type
    // the call writes.
    let read = unsafe {
        GetExitCodeProcess(handle, &mut exit_code) != 0
            && GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0
    };
    // SAFETY: `handle` is open, and nothing uses it after this.
    unsafe { CloseHandle(handle) };
    if !read || exit_code != STILL_ACTIVE {
        return None;
    }
    let hundreds_of_ns =
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let since_unix = Duration::from_nanos(hundreds_of_ns.saturating_mul(100))
        .checked_sub(Duration::from_secs(TO_UNIX_EPOCH))?;
    Some(SystemTime::UNIX_EPOCH + since_unix)
}

/// Elsewhere the start of a process isn't read, so no pid counts as the
/// process that wrote it down.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn start_time(_pid: u32) -> Option<SystemTime> {
    None
}
