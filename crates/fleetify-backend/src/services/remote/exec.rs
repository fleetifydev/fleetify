//! The remote-exec primitive: runs a shell body on a server and always
//! stops it. Every server tool sits on it.
//!
//! A run takes up to three ssh calls over the lease's connection:
//!
//! 1. Input bytes, when there are any, are staged into
//!    `~/.fleetify/run/<run_id>.in` (mode 0600).
//! 2. The launch script ([`launch_script`]) is uploaded the same way to
//!    `~/.fleetify/run/<run_id>.sh`.
//! 3. `exec /bin/sh ~/.fleetify/run/<run_id>.sh` runs it: the login shell
//!    parses only that fixed line. The body, the login `PATH` and every
//!    other value sit in the script, quoted by [`sh_quote`].
//!
//! The script deletes itself, then runs the body through `/bin/sh -c` in a
//! process group of its own, with the staged input (or nothing) as its
//! stdin, and writes the group to `<run_id>.pid`. sshd starts each command
//! in a session of its own, so the script usually leads its group and the
//! body joins it; when it doesn't, `setsid` (or `perl`) starts the body in
//! a new one. No `set -m`: dash and busybox turn job control off without a
//! terminal.
//!
//! Two things stop the group:
//! - **The watchdog.** The run's ssh stdin is a liveness pipe this side
//!   keeps open and never writes. A watchdog in the script reads it to EOF,
//!   then sends the group TERM and, 2 s later, KILL: a dropped connection
//!   or a killed local ssh ends the command.
//! - **The kill guard** ([`ExecGuard`]). Dropped before a normal exit (a
//!   Stop, a timeout, a dropped future or client), it spawns a separate ssh
//!   that sends the group TERM, then KILL, and removes the run's files. It
//!   never awaits in `Drop`.
//!
//! The script prints a marker line with the run's id on stdout and stderr
//! before the body starts; what came before it (a chatty login script) is
//! dropped. stdout and stderr are read as they stream, keeping the first
//! bytes up to the caps and counting the rest.
//!
//! A Windows server runs PowerShell bodies instead ([`exec_windows`]), with
//! the same three calls, the same marker and the same two stops: a job
//! object takes the process group's place ([`super::win::launch`]). Each
//! entry point checks the server's shell first ([`shell_of`]), so a body is
//! never sent to a shell it isn't written for.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::JoinHandle;

use super::errors::{stderr_tail, RemoteError};
use super::manager::{Lease, RemoteManager};
use super::platform::{shell_of, Shell};
use super::ssh_cmd::sh_quote;
use super::ssh_proc::SSH_FAILED;
use super::win;

/// Most bytes a transfer moves: a file read or written, or a command's
/// input.
pub const TRANSFER_CAP: usize = 16 * 1024 * 1024;
/// Where runs keep their files, under the server's home.
pub(super) const RUN_DIR: &str = ".fleetify/run";
/// Longest an upload of a launch script may take.
const SCRIPT_UPLOAD_WAIT: Duration = Duration::from_secs(30);
/// Longest a transfer of up to [`TRANSFER_CAP`] bytes may take.
const TRANSFER_WAIT: Duration = Duration::from_secs(300);
/// Longest the kill guard's ssh may take.
pub(super) const KILL_WAIT: Duration = Duration::from_secs(20);
/// How long the pipes may stay open after ssh exited.
const SETTLE: Duration = Duration::from_secs(1);
/// How long a timed-out run's pipes get to deliver what is left.
const SETTLE_TIMED_OUT: Duration = Duration::from_millis(500);
/// What starts the line the script prints before the body runs.
const MARK: &str = "@@FLEETIFY-RUN ";
/// Most bytes kept before the marker, while looking for it.
const PREAMBLE_MAX: usize = 64 * 1024;
/// Most bytes of a transfer's own output and errors kept.
const TRANSFER_OUTPUT: usize = 16 * 1024;
/// The status [`read_remote`]'s body exits with when the file is over the
/// cap.
const TOO_BIG: i32 = 90;
/// What a body or a name the scripts can't carry is refused with.
const NUL_REFUSED: &str = "A command can't contain a NUL character.";

/// How long a run may take and how much of its output is kept.
#[derive(Clone, Copy, Debug)]
pub struct ExecLimits {
    pub timeout: Duration,
    pub max_stdout: usize,
    pub max_stderr: usize,
}

impl Default for ExecLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            max_stdout: 100 * 1024,
            max_stderr: 100 * 1024,
        }
    }
}

/// What a run left. `status`: the body's exit status, none when it timed
/// out; `*_dropped`: bytes past the caps, not kept.
#[derive(Clone, Debug, Default)]
pub struct ExecOutput {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_dropped: u64,
    pub stderr_dropped: u64,
    pub timed_out: bool,
}

/// What the body reads on its stdin.
#[derive(Clone, Debug)]
pub enum ExecInput {
    /// Nothing (`/dev/null`).
    None,
    /// These bytes, staged in a 0600 file on the server first: the body
    /// never reads the ssh channel.
    Bytes(Vec<u8>),
}

/// Runs `body` with `/bin/sh -c` on the lease's server, with `input` as
/// its stdin, within `limits`. A timed-out run is stopped and comes back
/// with `timed_out` set and the output it had; ssh failing itself (status
/// 255) is an error. Dropping the future stops the run on the server. A
/// Windows server refuses it: its bodies go through [`exec_windows`].
pub async fn exec(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    body: &str,
    input: ExecInput,
    limits: ExecLimits,
) -> Result<ExecOutput, RemoteError> {
    check_input(body, &input)?;
    let shell = shell_of(mgr, lease).await?;
    if shell != Shell::Posix {
        return Err(RemoteError::Io(format!(
            "That command is written for Linux or macOS, and {} runs Windows.",
            lease.dest_label()
        )));
    }
    exec_in(mgr, lease, shell, body, input, limits).await
}

/// [`exec`] for a Windows server: runs `body`, a PowerShell script, after
/// the body prelude ([`win::BODY_PRELUDE`]), in a PowerShell of its own
/// under the launcher, and exits with `$global:fl_rc` unless the body
/// exits itself. The same limits, stops and errors. A server that isn't
/// Windows refuses it.
pub async fn exec_windows(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    body: &str,
    input: ExecInput,
    limits: ExecLimits,
) -> Result<ExecOutput, RemoteError> {
    check_input(body, &input)?;
    let shell = shell_of(mgr, lease).await?;
    if shell == Shell::Posix {
        return Err(RemoteError::Io(format!(
            "That command is written for Windows, and {} isn't a Windows server.",
            lease.dest_label()
        )));
    }
    exec_in(mgr, lease, shell, body, input, limits).await
}

/// Refuses what no run can carry: a NUL in the body, input over the cap.
fn check_input(body: &str, input: &ExecInput) -> Result<(), RemoteError> {
    if body.contains('\0') {
        return Err(RemoteError::Io(NUL_REFUSED.into()));
    }
    if let ExecInput::Bytes(bytes) = input {
        if bytes.len() > TRANSFER_CAP {
            return Err(RemoteError::Io(format!(
                "The input is larger than {}.",
                size_text(TRANSFER_CAP)
            )));
        }
    }
    Ok(())
}

/// Runs `body`, written for `shell` and checked by [`check_input`]: stages
/// the input and the launch script, then runs it ([`run_launched`]).
async fn exec_in(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    shell: Shell,
    body: &str,
    input: ExecInput,
    limits: ExecLimits,
) -> Result<ExecOutput, RemoteError> {
    let run_id = uuid::Uuid::new_v4().to_string();
    // Armed from the start: a drop during an upload still clears what it
    // left on the server.
    let guard = ExecGuard::new(mgr, lease, shell, &run_id);
    let staged = match input {
        ExecInput::None => false,
        ExecInput::Bytes(bytes) => {
            let name = format!("{run_id}.in");
            upload(mgr, lease, shell, &name, bytes, TRANSFER_WAIT).await?;
            true
        }
    };
    let line = match shell {
        Shell::Posix => {
            let path = mgr
                .last_probe(lease.connection_id())
                .await
                .map(|probe| probe.path)
                .filter(|path| !path.is_empty() && !path.contains('\0'));
            let script = launch_script(&run_id, body, path.as_deref(), staged);
            let name = format!("{run_id}.sh");
            upload(
                mgr,
                lease,
                shell,
                &name,
                script.into_bytes(),
                SCRIPT_UPLOAD_WAIT,
            )
            .await?;
            format!("exec /bin/sh ~/{RUN_DIR}/{run_id}.sh")
        }
        // No `PATH`: the session's own is current, and programs are
        // started by their absolute paths.
        Shell::Windows(login) => {
            let refused = || RemoteError::Io(NUL_REFUSED.into());
            let script = win::launch::exec_script(&run_id, body, staged).ok_or_else(refused)?;
            let name = format!("{run_id}.ps1");
            upload(
                mgr,
                lease,
                shell,
                &name,
                script.into_bytes(),
                SCRIPT_UPLOAD_WAIT,
            )
            .await?;
            win::run_line(login, &run_id).ok_or_else(refused)?
        }
    };
    run_launched(mgr, lease, &line, &run_id, limits, guard).await
}

/// Runs the staged launch script with `line` and reads the run's output
/// within `limits`: see the module docs. `guard` stops the run unless it
/// exits by itself.
async fn run_launched(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    line: &str,
    run_id: &str,
    limits: ExecLimits,
    mut guard: ExecGuard,
) -> Result<ExecOutput, RemoteError> {
    let label = lease.dest_label();
    let mut child = mgr.spawn(lease, line).await?;
    // The liveness pipe: open while this run lives, never written. Its EOF
    // is the watchdog's cue.
    let _alive = child.stdin.take();
    let marker = format!("{MARK}{run_id}\n").into_bytes();
    let stdout = Arc::new(Mutex::new(Capture::new(limits.max_stdout, &marker)));
    let stderr = Arc::new(Mutex::new(Capture::new(limits.max_stderr, &marker)));
    let mut readers = Readers(Vec::with_capacity(2));
    if let Some(pipe) = child.stdout.take() {
        readers
            .0
            .push(tokio::spawn(capture(pipe, Arc::clone(&stdout))));
    }
    if let Some(pipe) = child.stderr.take() {
        readers
            .0
            .push(tokio::spawn(capture(pipe, Arc::clone(&stderr))));
    }

    let waited = tokio::time::timeout(limits.timeout, child.wait()).await;
    let (status, timed_out) = match waited {
        Ok(status) => {
            let status = status.map_err(|e| {
                RemoteError::Io(format!("Couldn't run the command on {label}: {e}"))
            })?;
            readers.settle(SETTLE).await;
            (status.code(), false)
        }
        Err(_) => {
            // Killing the local ssh closes the channel; the guard stops
            // the group as this returns.
            drop(child);
            readers.settle(SETTLE_TIMED_OUT).await;
            (None, true)
        }
    };
    let (stdout, stdout_dropped) = stdout.lock().take();
    let (stderr, stderr_dropped) = stderr.lock().take();
    if status == Some(SSH_FAILED) {
        return Err(RemoteError::from_ssh(
            &String::from_utf8_lossy(&stderr),
            &label,
        ));
    }
    if !timed_out {
        guard.disarm();
    }
    Ok(ExecOutput {
        status,
        stdout,
        stderr,
        stdout_dropped,
        stderr_dropped,
        timed_out,
    })
}

/// The bytes of the file at `path` on the lease's server; relative to its
/// home unless absolute. Fails past `cap` bytes, saying so.
pub async fn read_remote(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    path: &str,
    cap: usize,
) -> Result<Vec<u8>, RemoteError> {
    let shell = shell_of(mgr, lease).await?;
    let body = match shell {
        Shell::Posix => posix_read_body(path, cap),
        Shell::Windows(_) => {
            win::launch::read_body(path, cap).ok_or_else(|| RemoteError::Io(NUL_REFUSED.into()))?
        }
    };
    let limits = ExecLimits {
        timeout: TRANSFER_WAIT,
        max_stdout: cap,
        max_stderr: TRANSFER_OUTPUT,
    };
    check_input(&body, &ExecInput::None)?;
    let out = exec_in(mgr, lease, shell, &body, ExecInput::None, limits).await?;
    if out.timed_out {
        return Err(transfer_timed_out(&format!("Reading {path}"), lease));
    }
    if out.status == Some(TOO_BIG) || out.stdout_dropped > 0 {
        return Err(RemoteError::Io(format!(
            "{path} is larger than {}.",
            size_text(cap)
        )));
    }
    if out.status != Some(0) {
        return Err(RemoteError::Io(format!(
            "Couldn't read {path}: {}",
            reason(&out)
        )));
    }
    Ok(out.stdout)
}

/// [`read_remote`]'s body on a POSIX server.
fn posix_read_body(path: &str, cap: usize) -> String {
    format!(
        r#"f={file}
if [ -d "$f" ]; then printf '%s\n' "It's a folder." >&2; exit 1; fi
s=$(wc -c < "$f") || exit 1
s=$(echo $s)
case $s in
''|*[!0-9]*) ;;
*) [ "$s" -le {cap} ] || exit {TOO_BIG} ;;
esac
exec cat < "$f"
"#,
        file = sh_quote(path),
    )
}

/// Writes `bytes` to the file at `path` on the lease's server, relative to
/// its home unless absolute: creates its folders, and replaces the file
/// atomically (a temporary file in the same folder, then `mv`), keeping
/// the mode of the file it replaces. A symlink is written through, in
/// place.
pub async fn write_remote(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    path: &str,
    bytes: &[u8],
) -> Result<(), RemoteError> {
    write_remote_if(mgr, lease, path, bytes, "").await
}

/// [`write_remote`], once `guard` passes on a POSIX server: shell lines run
/// before anything is written, which exit with a reason on stderr to refuse.
pub(super) async fn write_remote_if(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    path: &str,
    bytes: &[u8],
    guard: &str,
) -> Result<(), RemoteError> {
    if bytes.len() > TRANSFER_CAP {
        return Err(RemoteError::Io(format!(
            "The content for {path} is larger than {}.",
            size_text(TRANSFER_CAP)
        )));
    }
    let shell = shell_of(mgr, lease).await?;
    let body = match shell {
        Shell::Posix => format!("{guard}{}", posix_write_body(path)),
        Shell::Windows(_) => {
            win::launch::write_body(path).ok_or_else(|| RemoteError::Io(NUL_REFUSED.into()))?
        }
    };
    let limits = ExecLimits {
        timeout: TRANSFER_WAIT,
        max_stdout: TRANSFER_OUTPUT,
        max_stderr: TRANSFER_OUTPUT,
    };
    let input = ExecInput::Bytes(bytes.to_vec());
    check_input(&body, &input)?;
    let out = exec_in(mgr, lease, shell, &body, input, limits).await?;
    if out.timed_out {
        return Err(transfer_timed_out(&format!("Writing {path}"), lease));
    }
    if out.status != Some(0) {
        return Err(RemoteError::Io(format!(
            "Couldn't write {path}: {}",
            reason(&out)
        )));
    }
    Ok(())
}

/// [`write_remote`]'s body on a POSIX server.
fn posix_write_body(path: &str) -> String {
    format!(
        r#"f={file}
case $f in
*/) printf '%s\n' "It's a folder." >&2; exit 1 ;;
*/*) d=${{f%/*}}; [ -n "$d" ] || d=/ ;;
*) d=. ;;
esac
if [ -d "$f" ]; then printf '%s\n' "It's a folder." >&2; exit 1; fi
mkdir -p -- "$d" || exit 1
if [ -L "$f" ]; then exec cat > "$f"; fi
t="$d/.${{f##*/}}.fleetify-$$.tmp"
cat > "$t" || {{ rm -f "$t"; exit 1; }}
if [ -e "$f" ]; then
	m=$(stat -c %a -- "$f" 2>/dev/null || stat -f %Lp -- "$f" 2>/dev/null)
	[ -n "$m" ] && chmod "$m" "$t" 2>/dev/null
fi
mv -f -- "$t" "$f" || {{ rm -f "$t"; exit 1; }}
"#,
        file = sh_quote(path),
    )
}

/// The launch script of run `run_id`: see the module docs. `path`: the
/// login `PATH` to export; `staged`: the input waits in `<run_id>.in`.
fn launch_script(run_id: &str, body: &str, path: Option<&str>, staged: bool) -> String {
    let mut script = format!(
        "fl_d=\"$HOME/{RUN_DIR}\" fl_id={}\nrm -f \"$fl_d/$fl_id.sh\"\n",
        sh_quote(run_id)
    );
    if let Some(path) = path {
        script.push_str(&format!("PATH={}\nexport PATH\n", sh_quote(path)));
    }
    script.push_str(&format!("fl_body={}\n", sh_quote(body)));
    script.push_str(if staged {
        STAGED_INPUT
    } else {
        "exec 3</dev/null\n"
    });
    script.push_str(LAUNCH_HEAD);
    script.push_str(GROUP_START);
    script.push_str(LAUNCH_REST);
    script
}

/// Opens the staged input as fd 3 and removes its file: nothing is left
/// on disk, whatever happens next.
const STAGED_INPUT: &str = r#"exec 3<"$fl_d/$fl_id.in" || exit 126
rm -f "$fl_d/$fl_id.in"
"#;

/// The launch script after `fl_d`, `fl_id`, `PATH`, `fl_body` and fd 3
/// (the body's stdin) are set, up to the group's start. fd 4 keeps the ssh
/// channel for the watchdog: a background job's stdin is `/dev/null` unless
/// redirected. The body becomes the positional parameters
/// [`GROUP_START`] runs.
const LAUNCH_HEAD: &str = r#"exec 4<&0
printf '@@FLEETIFY-RUN %s\n' "$fl_id"
printf '@@FLEETIFY-RUN %s\n' "$fl_id" >&2
set -- /bin/sh -c "$fl_body"
"#;

/// Starts `"$@"` in the background in a process group of its own, with fd
/// 3 as its stdin, and sets `fl_pid` and `fl_pg`. The group: the script's
/// own when it leads one (`fl_pg` is `-pgid`), else a new one; a bare pid
/// when neither works. The command must not start with `-`: `setsid` and
/// `perl` would read it as an option. An agent's launch script
/// (`agent_run`) starts its agent with it too.
pub(super) const GROUP_START: &str = r#"if kill -0 -$$ 2>/dev/null; then
	"$@" <&3 3<&- 4<&- &
	fl_pid=$! fl_pg=-$$
elif command -v setsid >/dev/null 2>&1; then
	setsid "$@" <&3 3<&- 4<&- &
	fl_pid=$! fl_pg=-$!
elif command -v perl >/dev/null 2>&1; then
	perl -e 'setpgrp(0, 0); exec @ARGV or die' "$@" <&3 3<&- 4<&- &
	fl_pid=$! fl_pg=-$!
else
	"$@" <&3 3<&- 4<&- &
	fl_pid=$! fl_pg=$!
fi
"#;

/// The rest of the launch script, once the body runs. The watchdog ignores
/// TERM, as it may be in the group it stops, and reads with the `read`
/// builtin, so killing it leaves no child behind; stderr is closed first,
/// as bash reports the killed job there.
const LAUNCH_REST: &str = r#"exec 3<&-
fl_pidf="$fl_d/$fl_id.pid"
printf '%s\n' "$fl_pg" >"$fl_pidf"
(
	trap '' TERM
	while read -r fl_x; do :; done
	rm -f "$fl_pidf"
	kill -TERM $fl_pg
	sleep 2
	kill -KILL $fl_pg
) <&4 4<&- >/dev/null 2>&1 &
fl_dog=$!
exec 4<&-
wait "$fl_pid"
fl_rc=$?
exec 2>/dev/null
kill -KILL "$fl_dog"
rm -f "$fl_pidf"
exit "$fl_rc"
"#;

/// What stopping a run ends on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    /// The run's process group. What it started in a group of its own (a
    /// server an agent left running on purpose) stays.
    Group,
    /// Everything it started, wherever it went: the user stopped it.
    Everything,
}

/// The variable an agent's environment holds its run's id in, on a POSIX
/// server. All it starts inherits it, so a Stop finds a command that left
/// the agent's process group, or outlived the agent ([`SWEEP`]).
pub(super) const RUN_MARK: &str = "FLEETIFY_RUN_ID";

/// What the kill guard runs (with `sh -s`) for run `run_id`: waits up to
/// 3 s for the pidfile of a run that is still starting, removes the run's
/// files (`<run_id>.*`), sends its group TERM and, if anything is left 2 s
/// later, KILL; with [`Reach::Everything`], then the same for whatever else
/// the run started. An agent's run (`agent_run`) is stopped with it too.
pub(super) fn kill_script(run_id: &str, reach: Reach) -> String {
    let sweep = match reach {
        Reach::Group => "",
        Reach::Everything => SWEEP,
    };
    format!(
        "fl_d=\"$HOME/{RUN_DIR}\" fl_id={}\n{sweep}{KILL_REST}",
        sh_quote(run_id)
    )
}

/// Ends, as the kill script exits (it has several ways out), every process
/// whose environment marks it as the run's ([`RUN_MARK`]): an agent starts
/// its commands in sessions of their own, which a signal to its group
/// doesn't reach, and one that goes first leaves them to init. Linux only:
/// other servers have no `/proc` to read, and keep to the group.
///
/// `environ` is NUL-separated, and busybox's grep stops at the first NUL:
/// where grep does, `tr` splits each process's first.
const SWEEP: &str = r#"fl_mark="FLEETIFY_RUN_ID=$fl_id"
fl_left() {
	if printf 'a\0b\n' | grep -qF b; then
		grep -lF "$fl_mark" /proc/[0-9]*/environ
	else
		for fl_e in /proc/[0-9]*/environ; do
			[ -r "$fl_e" ] && tr '\0' '\n' <"$fl_e" | grep -qF "$fl_mark" && echo "$fl_e"
		done
	fi 2>/dev/null
}
fl_end() {
	for fl_e in $(fl_left); do
		fl_e=${fl_e#/proc/}
		kill "-$1" "${fl_e%/environ}" 2>/dev/null
	done
}
trap 'fl_end TERM; sleep 2; fl_end KILL' EXIT
"#;

const KILL_REST: &str = r#"fl_f="$fl_d/$fl_id.pid"
fl_n=0
while [ ! -s "$fl_f" ] && [ "$fl_n" -lt 3 ]; do sleep 1; fl_n=$((fl_n + 1)); done
fl_pg=$(cat "$fl_f" 2>/dev/null)
rm -f "$fl_d/$fl_id".*
case $fl_pg in
-[0-9]*|[0-9]*) ;;
*) exit 0 ;;
esac
case $fl_pg in
-*[!0-9]*|[0-9]*[!0-9]*) exit 0 ;;
esac
kill -TERM $fl_pg 2>/dev/null || exit 0
sleep 2
kill -KILL $fl_pg 2>/dev/null
exit 0
"#;

/// The ssh command and the script on its stdin that stop run `run_id` on a
/// server whose shell is `shell` ([`kill_script`], or its Windows sibling,
/// whose job object always ends everything).
pub(super) fn kill_call(shell: Shell, run_id: &str, reach: Reach) -> (String, Vec<u8>) {
    match shell {
        Shell::Posix => ("sh -s".to_owned(), kill_script(run_id, reach).into_bytes()),
        Shell::Windows(login) => (
            win::stdin_line(login),
            win::launch::kill_script(run_id)
                .unwrap_or_default()
                .into_bytes(),
        ),
    }
}

/// Writes `bytes` to `~/.fleetify/run/<name>` (mode 0600; on Windows,
/// owner-only), on a server whose shell is `shell`.
pub(super) async fn upload(
    mgr: &Arc<RemoteManager>,
    lease: &Lease,
    shell: Shell,
    name: &str,
    bytes: Vec<u8>,
    limit: Duration,
) -> Result<(), RemoteError> {
    let cmd = match shell {
        Shell::Posix => format!("umask 077 && mkdir -p ~/{RUN_DIR} && cat > ~/{RUN_DIR}/{name}"),
        Shell::Windows(login) => {
            win::upload_line(login, name).ok_or_else(|| RemoteError::Io(NUL_REFUSED.into()))?
        }
    };
    let out = mgr.run(lease, &cmd, Some(bytes), limit).await?;
    let label = lease.dest_label();
    if out.ssh_failed() {
        return Err(RemoteError::from_ssh(&out.stderr, &label));
    }
    if out.status != 0 {
        return Err(RemoteError::Io(format!(
            "Couldn't start the command on {label}: {}",
            stderr_tail(&out.stderr)
        )));
    }
    Ok(())
}

/// Stops a run that didn't end normally: see the module docs. Disarmed
/// once the run exits by itself.
struct ExecGuard {
    kill: Option<(Arc<RemoteManager>, Lease, Shell, String)>,
}

impl ExecGuard {
    fn new(mgr: &Arc<RemoteManager>, lease: &Lease, shell: Shell, run_id: &str) -> Self {
        Self {
            kill: Some((Arc::clone(mgr), lease.another(), shell, run_id.to_owned())),
        }
    }

    fn disarm(&mut self) {
        self.kill = None;
    }
}

impl Drop for ExecGuard {
    fn drop(&mut self) {
        let Some((mgr, lease, shell, run_id)) = self.kill.take() else {
            return;
        };
        // Without a runtime (the app is quitting) the watchdog stops the
        // run once the channel closes.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (cmd, script) = kill_call(shell, &run_id, Reach::Group);
        runtime.spawn(async move {
            let stopped = mgr.run_quiet(&lease, &cmd, Some(script), KILL_WAIT).await;
            if let Err(err) = stopped {
                // The kind alone: the message names the server.
                tracing::debug!(
                    error = ?err.kind(),
                    "remote: stopping a dropped command failed"
                );
            }
        });
    }
}

/// One output stream of a run: what came before the marker is dropped,
/// then the first `cap` bytes are kept and the rest counted.
struct Capture {
    cap: usize,
    marker: Vec<u8>,
    found: bool,
    pending: Vec<u8>,
    bytes: Vec<u8>,
    dropped: u64,
}

impl Capture {
    fn new(cap: usize, marker: &[u8]) -> Self {
        Self {
            cap,
            marker: marker.to_vec(),
            found: false,
            pending: Vec::new(),
            bytes: Vec::new(),
            dropped: 0,
        }
    }

    fn push(&mut self, data: &[u8]) {
        if self.found {
            self.keep(data);
            return;
        }
        self.pending.extend_from_slice(data);
        let at = self
            .pending
            .windows(self.marker.len())
            .position(|w| w == self.marker.as_slice());
        if let Some(at) = at {
            self.found = true;
            let rest = self.pending.split_off(at + self.marker.len());
            self.pending = Vec::new();
            self.keep(&rest);
        } else if self.pending.len() > PREAMBLE_MAX {
            // A login script's chatter: keep a tail the marker may start in.
            let excess = self.pending.len() - PREAMBLE_MAX / 2;
            self.pending.drain(..excess);
        }
    }

    fn keep(&mut self, data: &[u8]) {
        let room = self.cap.saturating_sub(self.bytes.len()).min(data.len());
        self.bytes.extend_from_slice(&data[..room]);
        self.dropped += (data.len() - room) as u64;
    }

    /// What was kept and how much was dropped. Without a marker, what came
    /// is all there is: ssh's own errors, or a server that couldn't start
    /// the script.
    fn take(&mut self) -> (Vec<u8>, u64) {
        if !self.found {
            self.found = true;
            let pending = std::mem::take(&mut self.pending);
            self.keep(&pending);
        }
        (std::mem::take(&mut self.bytes), self.dropped)
    }
}

/// Reads `pipe` to EOF into `into`, past the cap too, so the server never
/// blocks on a full channel.
async fn capture(mut pipe: impl AsyncRead + Unpin, into: Arc<Mutex<Capture>>) {
    let mut chunk = vec![0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => into.lock().push(&chunk[..n]),
        }
    }
}

/// The pipe readers of one run. Dropping it aborts them.
struct Readers(Vec<JoinHandle<()>>);

impl Readers {
    /// Waits up to `grace` for the readers to reach EOF.
    async fn settle(&mut self, grace: Duration) {
        let _ = tokio::time::timeout(grace, async {
            for reader in &mut self.0 {
                let _ = reader.await;
            }
        })
        .await;
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        for reader in &self.0 {
            reader.abort();
        }
    }
}

/// `n` bytes in words: whole MiB as such.
fn size_text(n: usize) -> String {
    const MIB: usize = 1024 * 1024;
    if n >= MIB && n.is_multiple_of(MIB) {
        format!("{} MiB", n / MIB)
    } else {
        format!("{n} bytes")
    }
}

/// Why a transfer failed, from its errors.
fn reason(out: &ExecOutput) -> String {
    let tail = stderr_tail(&String::from_utf8_lossy(&out.stderr));
    if tail.is_empty() {
        match out.status {
            Some(code) => format!("it exited with status {code}."),
            None => "it was stopped.".into(),
        }
    } else {
        tail
    }
}

fn transfer_timed_out(what: &str, lease: &Lease) -> RemoteError {
    RemoteError::Timeout(format!(
        "{what} on {} took too long, so it was stopped.",
        lease.dest_label()
    ))
}
