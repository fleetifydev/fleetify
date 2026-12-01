//! The masters this process runs, by pid, so quitting stops them. The app
//! exits through `process::exit`, which skips the `kill_on_drop` that
//! stops a master otherwise, so [`shutdown_masters`], called on the way
//! out, sends each one SIGTERM; ssh removes its socket as it exits. A
//! master that outlived its app anyway (a crash, a SIGKILL) is asked to
//! exit when the next manager starts ([`sweep`]): it would answer
//! `-O check` as if it were the new run's, and hold the socket a new master
//! needs. Windows has no masters, so there is nothing to do there.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};

/// The pids of the masters running now.
pub(super) struct MasterPids {
    pids: Mutex<BTreeSet<u32>>,
}

/// This process's masters.
pub(super) static MASTERS: MasterPids = MasterPids {
    pids: Mutex::new(BTreeSet::new()),
};

impl MasterPids {
    /// Tracks master `pid` until the guard drops.
    pub(super) fn track(&'static self, pid: u32) -> TrackedMaster {
        self.lock().insert(pid);
        TrackedMaster { pids: self, pid }
    }

    #[cfg(all(test, unix))]
    pub(super) fn contains(&self, pid: u32) -> bool {
        self.lock().contains(&pid)
    }

    /// The set. Nothing that changes it can panic halfway, so one a panic
    /// left poisoned is as good as before.
    fn lock(&self) -> MutexGuard<'_, BTreeSet<u32>> {
        self.pids.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// A master [`MASTERS`] tracks, until this drops.
pub(super) struct TrackedMaster {
    pids: &'static MasterPids,
    pid: u32,
}

impl Drop for TrackedMaster {
    fn drop(&mut self) {
        self.pids.lock().remove(&self.pid);
    }
}

/// Stops every master this process runs, for the app's exit: synchronous,
/// so it needs no runtime. Each gets SIGTERM, on which ssh removes its
/// socket and exits. A no-op on Windows, which has no masters.
pub fn shutdown_masters() {
    #[cfg(unix)]
    for pid in std::mem::take(&mut *MASTERS.lock()) {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            continue;
        };
        // SAFETY: `kill` takes plain integers; `pid` is a master this
        // process started and hasn't reaped (its guard is still alive).
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
}

#[cfg(unix)]
pub(super) use sweep::sweep;

#[cfg(unix)]
mod sweep {
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::time::Duration;

    use super::super::ssh_cmd::is_control_socket_name;
    use super::super::ssh_proc::is_private_dir;

    /// How long a leftover master gets to answer `-O exit`.
    const EXIT_WAIT: Duration = Duration::from_secs(5);

    /// Asks each master a previous run left in the control directory `dir`
    /// to exit (`ssh -O exit`), in the background, so starting up never
    /// waits on it. The directory is read now: a master this run starts
    /// later is never on the list. Only names Fleetify gives its sockets
    /// ([`is_control_socket_name`]) are touched, never through a symbolic
    /// link, and only in a directory private to this user. Nothing happens
    /// outside a tokio runtime.
    pub(in super::super) fn sweep(ssh_program: &Path, dir: &Path) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if !is_private_dir(dir) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let ours = entry
                .file_name()
                .to_str()
                .is_some_and(is_control_socket_name);
            // `file_type` doesn't follow a link.
            let plain = entry
                .file_type()
                .is_ok_and(|t| !t.is_symlink() && !t.is_dir());
            if ours && plain {
                runtime.spawn(exit_leftover(ssh_program.to_owned(), entry.path()));
            }
        }
    }

    /// `ssh -o ControlPath=<sock> -O exit x`: the destination is only
    /// there because ssh wants one.
    async fn exit_leftover(ssh_program: PathBuf, sock: PathBuf) {
        let mut cmd = fleetify_core::process::tokio_command(&ssh_program);
        cmd.arg("-o")
            .arg(format!("ControlPath={}", sock.display()))
            .args(["-O", "exit", "x"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let _ = tokio::time::timeout(EXIT_WAIT, cmd.status()).await;
    }
}
