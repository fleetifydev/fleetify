//! The processes a provider's own files name: whether one still runs as the
//! process that was written down ([`started_by`]), and which process started
//! it ([`parent_of`]).
//!
//! A pid alone says little. The process may have ended without taking its
//! entry away, and the system may have given its number to another since.
//! A provider that writes down its process also says when (a session's
//! opening, a service's registration), so a pid counts as that process
//! only while a process with that number runs that started no later than
//! that. One that has ended and that its parent hasn't taken note of yet (a
//! zombie) doesn't run: it holds nothing any more.

use std::time::{Duration, SystemTime};

/// How far a process's start may lie after the moment it is checked
/// against. Linux reads the start to the second, and the two moments come
/// from clocks read apart.
const SLACK: Duration = Duration::from_secs(2);

/// Whether process `pid` runs and started no later than `at`, give or take
/// [`SLACK`]: the process that wrote its pid down at `at`, not one that got
/// the number since. False for a pid that can't be one, and wherever the
/// start of a process can't be read. A moment so far off that the slack
/// can't be added to it comes after any process's start.
pub(super) fn started_by(pid: i64, at: SystemTime) -> bool {
    let Some(pid) = u32::try_from(pid).ok().filter(|&pid| pid != 0) else {
        return false;
    };
    start_time(pid)
        .is_some_and(|started| at.checked_add(SLACK).is_none_or(|latest| started <= latest))
}

/// Whether a process `pid` runs at all, whichever process it is. An entry
/// that can't be read, but whose process doesn't run, can't stand for a
/// session that is open. False for a pid that can't be one, and wherever
/// the start of a process can't be read ([`started_by`]).
pub(super) fn runs(pid: i64) -> bool {
    u32::try_from(pid)
        .ok()
        .filter(|&pid| pid != 0)
        .is_some_and(|pid| start_time(pid).is_some())
}

/// The process that started process `pid`, while it still runs. `None`
/// when no such process runs, the one that started it has ended, or that
/// can't be read.
///
/// What the system records as a process's parent can outlast the parent:
/// Windows keeps the number of the process that created one after that
/// process ends, and may give the number to another since. A parent starts
/// no later than its child, so a process with that number that started
/// after `pid` isn't its parent.
pub(super) fn parent_of(pid: u32) -> Option<u32> {
    let parent = recorded_parent(pid)?;
    let started = start_time(pid)?;
    start_time(parent)
        .is_some_and(|parent_started| parent_started <= started)
        .then_some(parent)
}

/// The process the system records as the one that started process `pid`.
/// `None` when no such process runs, or that can't be read.
///
/// On Linux, field 4 of its line in `/proc/<pid>/stat`. A process whose
/// parent ended has been handed to another (init, or a subreaper) by then.
#[cfg(target_os = "linux")]
fn recorded_parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Counted after the name, as in `start_time`: field 3 comes first.
    let after_name = &stat[stat.rfind(')')? + 1..];
    after_name.split_whitespace().nth(1)?.parse().ok()
}

/// On macOS, from the process's BSD information (`proc_pidinfo`).
#[cfg(target_os = "macos")]
fn recorded_parent(pid: u32) -> Option<u32> {
    bsd_info(pid).map(|info| info.pbi_ppid)
}

/// On Windows, from a snapshot of the processes (`CreateToolhelp32Snapshot`),
/// which names the process that created each one. That one may have ended
/// since, and its number gone to another ([`parent_of`]).
#[cfg(windows)]
fn recorded_parent(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: plain values in; INVALID_HANDLE_VALUE on failure, which is
    // checked before any use.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(u32::MAX),
        ..Default::default()
    };
    let mut parent = None;
    // SAFETY: `snapshot` is open, and `entry` is a PROCESSENTRY32W whose
    // `dwSize` says so, which each call fills in.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32ProcessID == pid {
            parent = Some(entry.th32ParentProcessID);
            break;
        }
        // SAFETY: as for `Process32FirstW`.
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    // SAFETY: `snapshot` is open, and nothing uses it after this.
    unsafe { CloseHandle(snapshot) };
    parent
}

/// Elsewhere no process's parent is read.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn recorded_parent(_pid: u32) -> Option<u32> {
    None
}

/// When process `pid` started. `None` when no such process runs, or its
/// start can't be read.
///
/// On Linux, from its line in `/proc/<pid>/stat`: field 22 is the start in
/// clock ticks since the system booted, and `/proc/stat` says when that
/// was (`btime`). Field 3 is what it is doing, which tells one that has
/// ended (`Z`, or `X` while it is taken away) from one that is stopped.
#[cfg(target_os = "linux")]
fn start_time(pid: u32) -> Option<SystemTime> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 2 is the process's name in parentheses, which may hold spaces
    // and parentheses itself: the fields are counted after the last `)`,
    // where field 3 comes first.
    let mut fields = stat[stat.rfind(')')? + 1..].split_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    // Field 22, with the first three taken.
    let ticks: u64 = fields.nth(18)?.parse().ok()?;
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
/// holds its start to the microsecond, and which it keeps back for one that
/// has ended.
#[cfg(target_os = "macos")]
fn start_time(pid: u32) -> Option<SystemTime> {
    let info = bsd_info(pid)?;
    Some(
        SystemTime::UNIX_EPOCH
            + Duration::from_secs(info.pbi_start_tvsec)
            + Duration::from_micros(info.pbi_start_tvusec),
    )
}

/// The BSD information macOS keeps of process `pid` (`proc_pidinfo`).
/// `None` when no such process runs, or it may not be asked.
#[cfg(target_os = "macos")]
fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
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
    Some(unsafe { info.assume_init() })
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
