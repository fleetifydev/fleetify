//! Starting an agent on a server, and always stopping it: the streaming
//! sibling of [`super::exec`] (spec §9.1, §9.3).
//!
//! [`start`] stages the run's files in `~/.fleetify/run/` (mode 0600), each
//! with `exec`'s upload:
//!
//! - **`<run_id>.<name>`**, the files the agent reads (Claude's MCP
//!   config), at [`staged_path`].
//! - **The launch script, `<run_id>.sh`.** It deletes itself, exports the
//!   login `PATH`, every env value (secrets included: they never reach a
//!   command line) and the run's id, enters the folder, and starts the
//!   agent in a process
//!   group of its own ([`GROUP_START`]) with the ssh channel as its stdin.
//!   It writes the group to `<run_id>.pid`, waits for the agent, removes
//!   the run's files and exits with the agent's status. It prints nothing:
//!   stdout is the agent's.
//! - **The watchdog, `<run_id>.dog.sh`,** run at once on a second ssh
//!   channel, the tether. It deletes itself, waits up to 10 s for the
//!   pidfile, then reads its stdin to EOF; this side keeps that stdin open
//!   and never writes to it. At EOF (the tether's ssh was killed, or the
//!   connection dropped) it runs the kill script: TERM the group, KILL it
//!   2 s later, remove the run's files.
//!
//! [`start`] hands back the agent's ssh, unspawned, for the bridge to run,
//! and an [`AgentRun`]. Stopping the run ([`AgentRun::stop`], or dropping
//! it) kills the tether and sends the kill script over a separate ssh; when
//! the user stopped it, the script ends every process the agent started
//! ([`Reach`]), not just the group.
//! When that can't reach the server, the run is noted as a pending kill
//! ([`super::run`]), finished before the next launch on that server and
//! whenever the connection comes back.
//!
//! A Windows server ([`shell_of`]) gets the same files and the same two
//! channels, in PowerShell ([`win::launch`]): `<run_id>.ps1` starts the
//! agent as a program, never through cmd, in a job object that ends every
//! process it started; `<run_id>.dog.ps1` is the watchdog. Both files are
//! owner-only, and the run bootstrap deletes each before it runs it.

use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use super::errors::RemoteError;
use super::exec::{
    kill_call, kill_script, upload, Reach, GROUP_START, KILL_WAIT, RUN_DIR, RUN_MARK,
};
use super::manager::{Lease, RemoteManager};
use super::model::is_absolute_remote_path;
use super::platform::{shell_of, Shell};
use super::ssh_cmd::sh_quote;
use super::win;

/// Longest the upload of one of a run's files may take.
const UPLOAD_WAIT: Duration = Duration::from_secs(30);
/// The names a run's own scripts and pidfile take, which a staged file
/// can't.
const RESERVED: &[&str] = &["sh", "pid", "dog.sh", "in"];
/// The names a run's own files take on a Windows server.
const WIN_RESERVED: &[&str] = &["ps1", "dog.ps1", "pid"];

/// What to run on the server, and how. `envs` and `files` may hold
/// secrets: they travel only inside 0600 (on Windows, owner-only) files.
pub struct AgentLaunch<'a> {
    /// The run's id ([`new_run_id`]), which names its files.
    pub run_id: &'a str,
    /// The agent's binary on the server: its path from the check.
    pub program: &'a str,
    pub args: &'a [String],
    pub envs: &'a [(String, String)],
    /// The absolute folder on the server the agent runs in.
    pub workdir: &'a str,
    /// The login `PATH` to export, when the server gave one. A Windows
    /// server sets none: the session's own is current.
    pub path: Option<&'a str>,
    /// `(name, bytes)`: staged as `<run_id>.<name>` ([`staged_path`]).
    pub files: Vec<(&'static str, Vec<u8>)>,
}

/// A new run's id.
pub fn new_run_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Where file `name` of run `run_id` is staged, under the server's `home`:
/// with backslashes under a Windows home (a drive path).
pub fn staged_path(home: &str, run_id: &str, name: &str) -> String {
    if win::paths::is_drive_path(home) {
        return win::paths::join(home, &format!("{}\\{run_id}.{name}", win::RUN_DIR));
    }
    format!("{}/{RUN_DIR}/{run_id}.{name}", home.trim_end_matches('/'))
}

/// One agent started on a server. Stopping it (or dropping it) ends the
/// agent's process group there. No `Debug`: nothing in it is for a log.
pub struct AgentRun {
    kill: Option<Kill>,
}

/// What stopping a run takes.
struct Kill {
    mgr: Arc<RemoteManager>,
    lease: Lease,
    /// What the kill script is written for.
    shell: Shell,
    run_id: String,
    /// The watchdog's ssh. Dropping it kills it, which closes the channel
    /// the watchdog reads.
    tether: Option<Child>,
}

impl AgentRun {
    /// Armed from the start: a failed upload still clears what it left.
    fn armed(mgr: &Arc<RemoteManager>, lease: &Lease, shell: Shell, run_id: &str) -> Self {
        Self {
            kill: Some(Kill {
                mgr: Arc::clone(mgr),
                lease: lease.another(),
                shell,
                run_id: run_id.to_owned(),
                tether: None,
            }),
        }
    }

    fn set_tether(&mut self, tether: Child) {
        if let Some(kill) = &mut self.kill {
            kill.tether = Some(tether);
        }
    }

    /// Stops the run, as far as `reach`: see the module docs. Does nothing
    /// the second time. It never waits; without a runtime (the app is
    /// quitting) only the tether is killed, and the masters' SIGTERM closes
    /// the rest.
    pub(super) fn stop(&mut self, reach: Reach) {
        let _ = self.stop_task(reach);
    }

    /// [`stop`](Self::stop), handing back the task that sends the kill
    /// script, for a caller that waits for it.
    pub(super) fn stop_task(&mut self, reach: Reach) -> Option<JoinHandle<()>> {
        let Kill {
            mgr,
            lease,
            shell,
            run_id,
            tether,
        } = self.kill.take()?;
        drop(tether);
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let (cmd, script) = kill_call(shell, &run_id, reach);
        Some(runtime.spawn(async move {
            let stopped = mgr.run_quiet(&lease, &cmd, Some(script), KILL_WAIT).await;
            let failed = match &stopped {
                Ok(out) => out.ssh_failed(),
                Err(_) => true,
            };
            if failed {
                super::run::note_pending_kill(lease.connection_id(), &run_id, reach);
                // The kind alone: the message names the server.
                tracing::debug!(
                    error = ?stopped.err().map(|e| e.kind()),
                    "remote: stopping an agent failed; it is stopped once the server is back"
                );
            }
        }))
    }
}

impl Drop for AgentRun {
    fn drop(&mut self) {
        self.stop(Reach::Group);
    }
}

/// Stages `launch` on the lease's server and starts its watchdog: the
/// agent's ssh, not spawned yet (stdin, stdout and stderr piped, killed
/// when dropped), and the run that stops it. On a Windows server
/// `launch.program` and `launch.args` are what starts there already
/// (`run::spawn_agent` rewrote them).
pub async fn start(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    launch: AgentLaunch<'_>,
) -> Result<(Command, AgentRun), RemoteError> {
    check(&launch)?;
    let shell = shell_of(mgr, lease).await?;
    check_for(shell, &launch)?;
    let run_id = launch.run_id.to_owned();
    let (dog_name, dog, script_name, script) = match shell {
        Shell::Posix => (
            format!("{run_id}.dog.sh"),
            format!(
                "fl_d=\"$HOME/{RUN_DIR}\" fl_id={}\n{WATCHDOG}{}",
                sh_quote(&run_id),
                kill_script(&run_id, Reach::Group)
            ),
            format!("{run_id}.sh"),
            launch_script(&launch),
        ),
        Shell::Windows(_) => {
            let args: Vec<&str> = launch.args.iter().map(String::as_str).collect();
            let cmdline = win::cmdline(launch.program, &args);
            let script = win::launch::agent_script(
                &run_id,
                launch.program,
                &cmdline,
                launch.workdir,
                launch.envs,
            )
            .ok_or_else(|| cant_start("a value can't be carried to the server"))?;
            let dog = win::launch::watchdog_script(&run_id)
                .ok_or_else(|| cant_start("the run's id isn't plain"))?;
            (
                format!("{run_id}.dog.ps1"),
                dog,
                format!("{run_id}.ps1"),
                script,
            )
        }
    };
    // Armed before the first upload: a failed one still clears what it left.
    let mut run = AgentRun::armed(mgr, lease, shell, &run_id);
    for (name, bytes) in launch.files {
        let name = format!("{run_id}.{name}");
        upload(mgr, lease, shell, &name, bytes, UPLOAD_WAIT).await?;
    }
    upload(mgr, lease, shell, &dog_name, dog.into_bytes(), UPLOAD_WAIT).await?;
    upload(
        mgr,
        lease,
        shell,
        &script_name,
        script.into_bytes(),
        UPLOAD_WAIT,
    )
    .await?;
    let (tether_line, agent_line) = match shell {
        Shell::Posix => (
            format!("exec /bin/sh ~/{RUN_DIR}/{dog_name}"),
            format!("exec /bin/sh ~/{RUN_DIR}/{script_name}"),
        ),
        Shell::Windows(login) => {
            let not_plain = || cant_start("the run's id isn't plain");
            (
                win::run_line(login, &format!("{run_id}.dog")).ok_or_else(not_plain)?,
                win::run_line(login, &run_id).ok_or_else(not_plain)?,
            )
        }
    };
    let tether = mgr.spawn(lease, &tether_line).await?;
    run.set_tether(tether);
    let cmd = mgr.agent_command(lease, &agent_line);
    Ok((cmd, run))
}

/// Stages `body` on the lease's server as `~/.fleetify/run/<run_id>.sh`
/// (mode 0600), after a line that deletes the script once it starts: what
/// a terminal there runs (a sign-in, an install). Hands back the command
/// that runs it. `run_id` must be plain (`[A-Za-z0-9-]`); `body` must
/// quote what it runs itself. On a Windows server `body` is PowerShell,
/// staged owner-only as `<run_id>.ps1` ([`win::launch::terminal_script`]).
pub async fn stage_script(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    run_id: &str,
    body: String,
) -> Result<String, RemoteError> {
    let plain = !run_id.is_empty()
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let not_plain =
        || RemoteError::Io("Couldn't prepare the terminal: its script isn't plain.".into());
    if !plain || body.contains('\0') {
        return Err(not_plain());
    }
    let shell = shell_of(mgr, lease).await?;
    if let Shell::Windows(login) = shell {
        let script = win::launch::terminal_script(run_id, &body).ok_or_else(not_plain)?;
        let line = win::run_line(login, run_id).ok_or_else(not_plain)?;
        let name = format!("{run_id}.ps1");
        upload(mgr, lease, shell, &name, script.into_bytes(), UPLOAD_WAIT).await?;
        return Ok(line);
    }
    let script = format!(
        "fl_d=\"$HOME/{RUN_DIR}\" fl_id={}\nrm -f \"$fl_d/$fl_id.sh\"\n{body}",
        sh_quote(run_id)
    );
    let name = format!("{run_id}.sh");
    upload(mgr, lease, shell, &name, script.into_bytes(), UPLOAD_WAIT).await?;
    Ok(format!("exec /bin/sh ~/{RUN_DIR}/{name}"))
}

/// Refuses what the launch script can't carry: a NUL anywhere, an env
/// name that isn't a plain shell name, a staged file name that isn't a
/// plain word or is one of the run's own, a relative folder, a program
/// that would read as an option. [`check_for`] then holds the folder to
/// the server's own kind of path.
fn check(launch: &AgentLaunch<'_>) -> Result<(), RemoteError> {
    let refuse = |what: &str| {
        Err(RemoteError::Io(format!(
            "Couldn't start the agent: {what}."
        )))
    };
    let id_ok = !launch.run_id.is_empty()
        && launch
            .run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !id_ok {
        return refuse("the run's id isn't plain");
    }
    if launch.program.is_empty() || launch.program.starts_with('-') {
        return refuse("its program isn't a path");
    }
    if !is_absolute_remote_path(launch.workdir) {
        return refuse("its folder isn't an absolute path");
    }
    let mut words = std::iter::once(launch.program)
        .chain(std::iter::once(launch.workdir))
        .chain(launch.path)
        .chain(launch.args.iter().map(String::as_str))
        .chain(launch.envs.iter().map(|(_, v)| v.as_str()));
    if words.any(|w| w.contains('\0')) {
        return refuse("a value contains a NUL character");
    }
    for (name, _) in launch.envs {
        if !env_name_ok(name) {
            return refuse("an environment variable's name isn't plain");
        }
    }
    for (name, _) in &launch.files {
        let plain = !name.is_empty()
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !plain || RESERVED.contains(name) {
            return refuse("a staged file's name isn't plain");
        }
    }
    Ok(())
}

/// What [`check`] can't know before the server's shell: the folder is a
/// POSIX path on a POSIX server and a drive path on a Windows one, and on
/// Windows a staged file's name is one its upload carries (no `_`) and
/// none of the run's own there.
fn check_for(shell: Shell, launch: &AgentLaunch<'_>) -> Result<(), RemoteError> {
    match shell {
        Shell::Posix if !launch.workdir.starts_with('/') => {
            Err(cant_start("its folder isn't an absolute path"))
        }
        Shell::Posix => Ok(()),
        Shell::Windows(_) => {
            if !win::paths::is_drive_path(launch.workdir) {
                return Err(cant_start("its folder isn't an absolute path"));
            }
            let clash = launch
                .files
                .iter()
                .any(|(name, _)| name.contains('_') || WIN_RESERVED.contains(name));
            if clash {
                return Err(cant_start("a staged file's name isn't plain"));
            }
            Ok(())
        }
    }
}

/// The agent can't start, for `what`.
fn cant_start(what: &str) -> RemoteError {
    RemoteError::Io(format!("Couldn't start the agent: {what}."))
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`.
fn env_name_ok(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The launch script of `launch`: see the module docs.
fn launch_script(launch: &AgentLaunch<'_>) -> String {
    let mut script = format!(
        "fl_d=\"$HOME/{RUN_DIR}\" fl_id={}\nrm -f \"$fl_d/$fl_id.sh\"\n",
        sh_quote(launch.run_id)
    );
    if let Some(path) = launch.path.filter(|p| !p.is_empty()) {
        script.push_str(&format!("PATH={}\nexport PATH\n", sh_quote(path)));
    }
    for (name, value) in launch.envs {
        script.push_str(&format!("{name}={}\nexport {name}\n", sh_quote(value)));
    }
    script.push_str(&format!("{RUN_MARK}=$fl_id\nexport {RUN_MARK}\n"));
    // An absolute path, so it can't read as an option. A folder that isn't
    // there leaves nothing behind.
    script.push_str(&format!(
        "cd {} || {{ rm -f \"$fl_d/$fl_id\".*; exit 125; }}\n",
        sh_quote(launch.workdir)
    ));
    // The ssh channel stays the agent's stdin: a background job's is
    // `/dev/null` unless redirected.
    script.push_str("exec 3<&0\nset --");
    for word in std::iter::once(launch.program).chain(launch.args.iter().map(String::as_str)) {
        script.push(' ');
        script.push_str(&sh_quote(word));
    }
    script.push('\n');
    script.push_str(GROUP_START);
    script.push_str(AGENT_REST);
    script
}

/// The rest of an agent's launch script, once the agent runs.
const AGENT_REST: &str = r#"exec 3<&-
printf '%s\n' "$fl_pg" >"$fl_d/$fl_id.pid"
wait "$fl_pid"
fl_rc=$?
rm -f "$fl_d/$fl_id".*
exit "$fl_rc"
"#;

/// The watchdog, after `fl_d` and `fl_id` are set and before the kill
/// script: see the module docs. It writes nothing, so a closed channel
/// can't stop it with SIGPIPE.
const WATCHDOG: &str = r#"rm -f "$fl_d/$fl_id.dog.sh"
exec >/dev/null 2>&1
trap '' HUP
fl_n=0
while [ ! -s "$fl_d/$fl_id.pid" ] && [ "$fl_n" -lt 10 ]; do sleep 1; fl_n=$((fl_n + 1)); done
[ -s "$fl_d/$fl_id.pid" ] || exit 0
while read -r fl_x; do :; done
"#;
