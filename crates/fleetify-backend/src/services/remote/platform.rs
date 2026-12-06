//! Which shell a server speaks: POSIX `sh`, or Windows PowerShell behind
//! the login shell Windows' sshd runs every command through.
//!
//! Every operation that differs by platform starts with [`shell_of`]:
//! [`Shell::Posix`] runs today's POSIX code unchanged, [`Shell::Windows`]
//! its sibling in [`super::win`]. The answer comes from the connection's
//! last probe; before the first probe has landed, one polyglot ping asks
//! the server ([`ping_shell`]). Only a server found to be Windows gets
//! PowerShell: one the probe couldn't read is POSIX, as every server was
//! before Windows servers were known.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use super::errors::RemoteError;
use super::manager::{Lease, RemoteManager};
use super::probe::{Platform, ProbeResult};

/// The shell Windows' sshd runs a command line through (its
/// `DefaultShell`): cmd unless the server's admin set PowerShell. Any other
/// default shell is treated as cmd.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WinLogin {
    Cmd,
    PowerShell,
}

/// What a server's commands are written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Posix,
    Windows(WinLogin),
}

/// The ping a server answers before its first probe: cmd expands `%OS%`
/// and prints the rest literally; PowerShell prints `%OS%`, then expands
/// `$env:OS` on a line of its own; a POSIX shell prints `%OS%` and fails
/// on (or prints) the rest, never `Windows_NT`.
const PING: &str = "echo %OS%;$env:OS";
/// Longest the ping may take.
const PING_WAIT: Duration = Duration::from_secs(15);

/// The shell a probe found: PowerShell only for a server it found to be
/// Windows; POSIX for one it couldn't read, too.
pub fn shell_from(probe: &ProbeResult) -> Shell {
    match probe.platform {
        Platform::Windows => {
            Shell::Windows(probe.windows.as_ref().map_or(WinLogin::Cmd, |w| w.login))
        }
        Platform::Posix | Platform::Unknown => Shell::Posix,
    }
}

/// The shell of the lease's server: from its last probe, else from the
/// ping (one round trip over the connection, not cached), which tells a
/// Windows server from the rest before its first probe has landed. Only
/// ssh failing itself is an error.
pub async fn shell_of(mgr: &Arc<RemoteManager>, lease: &Lease) -> Result<Shell, RemoteError> {
    if let Some(probe) = mgr.last_probe(lease.connection_id()).await {
        return Ok(shell_from(&probe));
    }
    let out = mgr.run(lease, PING, None, PING_WAIT).await?;
    if out.ssh_failed() {
        return Err(RemoteError::from_ssh(&out.stderr, &lease.dest_label()));
    }
    Ok(ping_shell(&String::from_utf8_lossy(&out.stdout)))
}

/// The shell the ping's output shows: see [`PING`].
fn ping_shell(stdout: &str) -> Shell {
    let lines: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.iter().any(|line| line.starts_with("Windows_NT;")) {
        return Shell::Windows(WinLogin::Cmd);
    }
    let powershell = lines
        .iter()
        .position(|line| *line == "%OS%")
        .is_some_and(|at| lines[at + 1..].contains(&"Windows_NT"));
    if powershell {
        Shell::Windows(WinLogin::PowerShell)
    } else {
        Shell::Posix
    }
}
