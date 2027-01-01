//! Handing a checked target to the system opener.

use super::*;

/// Whether the app runs under WSL, decided the way `open::that` decides to
/// try `wslview` (`is_wsl::is_wsl`, in open 5.3.5's `unix.rs`).
pub(super) fn running_under_wsl() -> bool {
    #[cfg(target_os = "linux")]
    {
        is_wsl::is_wsl()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The one call into the system opener. On Windows, `ShellExecuteExW`
/// (`that_detached` with `shellexecute-on-windows`), never `cmd`. Elsewhere
/// `open::that`, which reports a launcher's failed exit status, waited on
/// for at most `LAUNCH_WAIT`.
#[allow(clippy::disallowed_methods)]
pub(super) fn launch(target: impl AsRef<OsStr>) -> io::Result<()> {
    #[cfg(windows)]
    {
        open::that_detached(target)
    }
    #[cfg(not(windows))]
    {
        let target = target.as_ref().to_owned();
        wait_for_launch(move || open::that(target), LAUNCH_WAIT)
    }
}

/// How long to wait for the system opener to report how it went.
#[cfg(not(windows))]
const LAUNCH_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Run an opener on its own thread and wait at most `wait` for its result.
/// One still running by then has started the app: xdg-open without a
/// desktop environment runs the browser in the foreground and returns only
/// when it exits, which blocked the caller (an async worker, a
/// command of the UI) for as long as the browser stayed open.
#[cfg_attr(windows, allow(dead_code))]
pub(super) fn wait_for_launch(
    open: impl FnOnce() -> io::Result<()> + Send + 'static,
    wait: std::time::Duration,
) -> io::Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(open());
    });
    match rx.recv_timeout(wait) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(()),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(io::Error::other("the system opener stopped unexpectedly"))
        }
    }
}
