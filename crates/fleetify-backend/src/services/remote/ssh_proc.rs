//! Running ssh for the connection manager: commands that carry the askpass
//! environment, control-socket operations, remote commands, the collection
//! of ssh's stderr, and the checks on the control directory.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant};

use super::errors::{user_message, ErrorKind, RemoteError, PROMPT_TIMED_OUT};
use super::manager::{CmdOutput, RemoteManagerConfig};
use super::prompts::{PromptBroker, TokenGuard};
use super::ssh_cmd::{
    askpass_env, batch_options, common_options, control_options, control_path, key_only_options,
    no_master_options, AskpassEnv, SshDest,
};

/// Longest an `-O check`/`-O exit` or a heartbeat command may take.
pub(super) const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// The status ssh exits with when it fails itself; any other is the remote
/// command's.
pub(super) const SSH_FAILED: i32 = 255;
/// How often a command that asks the user looks at its questions.
const ASK_POLL: Duration = Duration::from_millis(200);
/// How long ssh's stderr may stay open after ssh exited (a process it
/// started, such as askpass, can hold it).
const STDERR_EOF_WAIT: Duration = Duration::from_millis(500);
/// Most bytes of a master's stderr kept.
const STDERR_KEEP: usize = 16 * 1024;
const ASKPASS_ROUTE: &str = "/api/internal/remote/askpass";
/// How long past the prompt timeout a streaming command without a master
/// keeps its askpass token: it signs in when it starts, and a passphrase
/// question waits for the user at most the prompt timeout.
const SIGN_IN_SLACK: Duration = Duration::from_secs(60);

/// Runs ssh: the config and the broker its questions go to. Links hold it
/// without holding the manager.
pub(super) struct Ssh {
    pub(super) cfg: RemoteManagerConfig,
    pub(super) broker: Arc<PromptBroker>,
    /// Every remote command connects by itself, whatever masters there are.
    pub(super) no_master: bool,
    /// Remote commands ask nothing ([`batch_options`]).
    pub(super) batch: bool,
}

impl Ssh {
    pub(super) fn new(cfg: RemoteManagerConfig, broker: Arc<PromptBroker>) -> Ssh {
        Ssh {
            cfg,
            broker,
            no_master: false,
            batch: false,
        }
    }

    /// This ssh with each remote command signing in by itself, off
    /// Fleetify's masters and any the user's ssh config asks for.
    pub(super) fn direct(&self) -> Ssh {
        Ssh {
            no_master: true,
            ..self.variant()
        }
    }

    /// This ssh with remote commands that ask nothing: for the checks
    /// nobody waits on when there are no masters, where each command signs
    /// in by itself.
    pub(super) fn batch(&self) -> Ssh {
        Ssh {
            batch: true,
            ..self.variant()
        }
    }

    fn variant(&self) -> Ssh {
        Ssh {
            cfg: self.cfg.clone(),
            broker: Arc::clone(&self.broker),
            no_master: self.no_master,
            batch: self.batch,
        }
    }

    /// Whether connections keep a master (macOS, Linux); without one
    /// (Windows) every command signs in by itself.
    pub(super) fn has_masters(&self) -> bool {
        self.cfg.control_dir.is_some()
    }

    /// A token for one ssh run of connection `id`: its prompts say whether
    /// the connection has no master, so the dialog can say why it asks
    /// again.
    pub(super) fn token(&self, id: &str, interactive: bool) -> TokenGuard {
        self.broker
            .issue_token_for(id, interactive, !self.has_masters())
    }

    /// An `ssh` whose questions go to the broker under `token`, with null
    /// stdio and killed when dropped.
    pub(super) fn command(&self, token: &TokenGuard) -> tokio::process::Command {
        let mut cmd = fleetify_core::process::tokio_command(&self.cfg.ssh_program);
        if let Some(program) = &self.cfg.askpass_program {
            let askpass = AskpassEnv {
                program: program.clone(),
                url: askpass_url(),
                token: token.token.clone(),
            };
            cmd.envs(askpass_env(&askpass, std::env::var_os("DISPLAY").is_some()));
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        cmd
    }

    /// Saved server `id`'s control socket at `dest`: none without a
    /// control directory.
    pub(super) fn socket(&self, id: &str, dest: &SshDest) -> Option<PathBuf> {
        let dir = self.cfg.control_dir.as_deref()?;
        Some(control_path(dir, id, &dest.args(&self.cfg.home)))
    }

    /// `ssh -O <op>` on the control socket `sock` of connection `id` at
    /// `dest`. None when ssh didn't start or took too long.
    pub(super) async fn control(
        &self,
        id: &str,
        sock: &Path,
        dest: &SshDest,
        op: &str,
    ) -> Option<Output> {
        self.control_with(id, sock, dest, op, &[]).await
    }

    /// [`control`](Self::control) with `extra` options before the
    /// destination (`-O forward -R …`), stdout and stderr kept.
    pub(super) async fn control_with(
        &self,
        id: &str,
        sock: &Path,
        dest: &SshDest,
        op: &str,
        extra: &[String],
    ) -> Option<Output> {
        let token = self.token(id, false);
        let mut cmd = self.command(&token);
        cmd.args(control_options(sock, false))
            .args(["-O", op])
            .args(extra)
            .args(dest.args(&self.cfg.home))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        timeout(CHECK_TIMEOUT, cmd.output()).await.ok()?.ok()
    }

    pub(super) async fn master_up(&self, id: &str, sock: &Path, dest: &SshDest) -> bool {
        let check = self.control(id, sock, dest, "check").await;
        check.is_some_and(|out| out.status.success())
    }

    /// Removes the socket `sock` a killed master left: while it is there a
    /// new master can't listen, and ssh carries on without one.
    pub(super) async fn clear_stale_socket(&self, id: &str, sock: &Path, dest: &SshDest) {
        let Some(check) = self.control(id, sock, dest, "check").await else {
            return;
        };
        if stale_socket(&String::from_utf8_lossy(&check.stderr), sock) {
            let _ = std::fs::remove_file(sock);
        }
    }

    pub(super) async fn exec(
        &self,
        id: &str,
        dest: &SshDest,
        remote_cmd: &str,
        stdin: Option<Vec<u8>>,
        limit: Duration,
        interactive: bool,
    ) -> Result<CmdOutput, RemoteError> {
        let label = dest.label();
        let token = self.token(id, interactive);
        let finished = self.start(id, &token, dest, remote_cmd, stdin)?;
        match timeout(limit, finished).await {
            Ok(out) => cmd_output(out, &label),
            // Dropping the child killed it.
            Err(_) => Err(timed_out(&label)),
        }
    }

    /// [`exec`](Self::exec) with ssh's questions put to the user under
    /// connection `id`. Time a question waits for them doesn't count toward
    /// `limit`, which starts over once it is answered; a question they turn
    /// down, or that waits too long, stops ssh and ends as Cancelled.
    pub(super) async fn exec_asking(
        &self,
        id: &str,
        dest: &SshDest,
        remote_cmd: &str,
        stdin: Option<Vec<u8>>,
        limit: Duration,
    ) -> Result<CmdOutput, RemoteError> {
        let label = dest.label();
        let token = self.token(id, true);
        let finished = self.start(id, &token, dest, remote_cmd, stdin)?;
        tokio::pin!(finished);
        let cancelled = || cancelled(&token, &label);
        let mut deadline = Instant::now() + limit;
        loop {
            // ssh asks a turned-down password again: stop it at once
            // (dropping `finished` kills it).
            if token.cancelled() {
                return Err(cancelled());
            }
            if self.broker.pending_for(&token.token).is_some() {
                deadline = Instant::now() + limit;
            } else if Instant::now() >= deadline {
                return Err(timed_out(&label));
            }
            tokio::select! {
                out = &mut finished => {
                    // ssh fails once the answer is turned down: a cancel,
                    // not a refused sign-in.
                    if token.cancelled() {
                        return Err(cancelled());
                    }
                    return cmd_output(out, &label);
                }
                () = sleep(ASK_POLL) => {}
            }
        }
    }

    /// Starts `remote_cmd` on `dest` (through connection `id`'s master,
    /// when there is one and `no_master` doesn't keep it off) with ssh's
    /// questions under `token`: what feeds it `stdin` and resolves to its
    /// output. Dropping that kills ssh.
    fn start(
        &self,
        id: &str,
        token: &TokenGuard,
        dest: &SshDest,
        remote_cmd: &str,
        stdin: Option<Vec<u8>>,
    ) -> Result<impl Future<Output = std::io::Result<Output>>, RemoteError> {
        let options = if self.batch {
            batch_options()
        } else {
            common_options()
        };
        let mut cmd = self.remote_command(id, token, dest, remote_cmd, options);
        if stdin.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let mut child = cmd.spawn().map_err(|e| spawn_error(&e, &dest.label()))?;
        let pipe = child.stdin.take();
        Ok(async move {
            let feed = async move {
                if let (Some(mut pipe), Some(input)) = (pipe, stdin) {
                    // A command that stops reading early closes the pipe.
                    let _ = pipe.write_all(&input).await;
                }
            };
            tokio::join!(feed, child.wait_with_output()).1
        })
    }

    /// Starts `remote_cmd` on `dest` as [`start`](Self::start) does, and
    /// hands back its ssh with stdin, stdout and stderr piped, for a caller
    /// that streams. Through a master there is nothing to ask, and it asks
    /// nothing (`BatchMode=yes`). Without one (Windows) it signs in again
    /// with a key and may ask that key's passphrase
    /// ([`agent_command`](Self::agent_command)).
    pub(super) fn spawn(
        &self,
        id: &str,
        dest: &SshDest,
        remote_cmd: &str,
    ) -> Result<tokio::process::Child, RemoteError> {
        self.agent_command(id, dest, remote_cmd)
            .spawn()
            .map_err(|e| spawn_error(&e, &dest.label()))
    }

    /// The ssh that runs `remote_cmd` on `dest` for a caller that streams
    /// (an agent on the server), stdin, stdout and stderr piped, killed when
    /// dropped. Through connection `id`'s master it asks nothing
    /// (`BatchMode=yes`). Without masters (Windows) it signs in by itself
    /// with a key only ([`key_only_options`]): a passphrase the key needs
    /// is asked at once, as the user waits on the run, and kept for the
    /// connection by the broker. Its token outlives this call by the time a
    /// sign-in can take, since the caller holds only the process.
    pub(super) fn agent_command(
        &self,
        id: &str,
        dest: &SshDest,
        remote_cmd: &str,
    ) -> tokio::process::Command {
        let direct = !self.has_masters();
        let token = self.token(id, direct);
        let options = if direct {
            key_only_options()
        } else {
            batch_options()
        };
        let mut cmd = self.remote_command(id, &token, dest, remote_cmd, options);
        cmd.stdin(Stdio::piped()).kill_on_drop(true);
        if direct {
            self.hold_for_sign_in(token);
        }
        cmd
    }

    /// Keeps `token` alive for as long as a sign-in may take: the prompt
    /// timeout and [`SIGN_IN_SLACK`]. Outside a runtime it drops at once.
    fn hold_for_sign_in(&self, token: TokenGuard) {
        let hold = self.cfg.prompt_timeout + SIGN_IN_SLACK;
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                sleep(hold).await;
                drop(token);
            });
        }
    }

    /// The ssh that holds a reverse forward for connection `id` without a
    /// master (Windows): `ssh -N -R 127.0.0.1:0:127.0.0.1:<local_port>`,
    /// signing in by itself with a key only, as
    /// [`agent_command`](Self::agent_command) does. ssh picks the server's
    /// port and says so on stderr (`Allocated port N …`), which is piped;
    /// `LogLevel=INFO` comes first so a user's `LogLevel QUIET` can't hide
    /// it. It exits if the forward is refused (`ExitOnForwardFailure`), and
    /// is killed when dropped. Its token goes with it: the caller keeps
    /// both while the forward lives.
    pub(super) fn tunnel_command(
        &self,
        id: &str,
        dest: &SshDest,
        local_port: u16,
    ) -> (tokio::process::Command, TokenGuard) {
        let token = self.token(id, true);
        let mut cmd = self.command(&token);
        cmd.args(no_master_options())
            .args([
                "-N",
                "-o",
                "LogLevel=INFO",
                "-o",
                "ExitOnForwardFailure=yes",
            ])
            .args(key_only_options())
            .arg("-R")
            .arg(format!("127.0.0.1:0:127.0.0.1:{local_port}"))
            .args(dest.args(&self.cfg.home))
            .stderr(Stdio::piped());
        (cmd, token)
    }

    /// The ssh that runs `remote_cmd` on `dest`: through connection `id`'s
    /// master when there is one and `no_master` doesn't keep it off, flags
    /// before the destination and `--` before the command, stdout and
    /// stderr piped. `options`: how it signs in ([`common_options`],
    /// [`batch_options`] or [`key_only_options`]).
    fn remote_command(
        &self,
        id: &str,
        token: &TokenGuard,
        dest: &SshDest,
        remote_cmd: &str,
        options: Vec<String>,
    ) -> tokio::process::Command {
        let mut cmd = self.command(token);
        if self.no_master {
            cmd.args(no_master_options());
        } else if let Some(sock) = self.socket(id, dest) {
            cmd.args(control_options(&sock, false));
        }
        cmd.args(options)
            .args(dest.args(&self.cfg.home))
            .args(["--", remote_cmd])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }
}

/// A remote command's outcome, from waiting for its ssh.
fn cmd_output(out: std::io::Result<Output>, label: &str) -> Result<CmdOutput, RemoteError> {
    let out =
        out.map_err(|e| RemoteError::Io(format!("Couldn't run the command on {label}: {e}")))?;
    Ok(CmdOutput {
        status: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn timed_out(label: &str) -> RemoteError {
    RemoteError::Timeout(user_message(ErrorKind::Timeout, label))
}

/// Collects what a process writes to a pipe, keeping the last
/// [`STDERR_KEEP`] bytes.
pub(super) struct Collector {
    buf: Arc<parking_lot::Mutex<Vec<u8>>>,
    task: Option<JoinHandle<()>>,
}

impl Collector {
    pub(super) fn start(pipe: Option<impl AsyncRead + Unpin + Send + 'static>) -> Self {
        let buf = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let task = pipe.map(|mut pipe| {
            let buf = Arc::clone(&buf);
            tokio::spawn(async move {
                let mut chunk = [0u8; 4096];
                while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
                    let mut buf = buf.lock();
                    buf.extend_from_slice(&chunk[..n]);
                    let excess = buf.len().saturating_sub(STDERR_KEEP);
                    buf.drain(..excess);
                }
            })
        });
        Self { buf, task }
    }

    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.buf.lock()).into_owned()
    }

    /// All of it, once the pipe closed or [`STDERR_EOF_WAIT`] passed.
    pub(super) async fn finish(&mut self) -> String {
        if let Some(mut task) = self.task.take() {
            if timeout(STDERR_EOF_WAIT, &mut task).await.is_err() {
                task.abort();
            }
        }
        self.text()
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

/// An error of `kind` the manager decides, not ssh's stderr.
pub(super) fn ssh_error(kind: ErrorKind, label: &str, detail: String) -> RemoteError {
    RemoteError::Ssh {
        kind,
        message: user_message(kind, label),
        detail,
    }
}

/// The Cancelled error of an ssh run whose question under `token` went
/// unanswered: turned down, or left until it timed out, which it says.
pub(super) fn cancelled(token: &TokenGuard, label: &str) -> RemoteError {
    let message = if token.timed_out() {
        PROMPT_TIMED_OUT.to_owned()
    } else {
        user_message(ErrorKind::Cancelled, label)
    };
    RemoteError::Ssh {
        kind: ErrorKind::Cancelled,
        message,
        detail: String::new(),
    }
}

/// ssh not starting: a missing program gets the install hint.
pub(super) fn spawn_error(e: &std::io::Error, label: &str) -> RemoteError {
    if e.kind() == std::io::ErrorKind::NotFound {
        ssh_error(ErrorKind::SshMissing, label, e.to_string())
    } else {
        RemoteError::Io(format!("Couldn't start ssh: {e}"))
    }
}

/// The askpass route on this backend: the port `serve` bound
/// (`internal_auth::backend_url`), read when ssh starts. Never an
/// inherited `FLEETIFY_BACKEND_URL` or a default port, which would send
/// ssh's question and the run's token to another process (another
/// Fleetify instance on 8765, say).
fn askpass_url() -> String {
    let base = crate::services::internal_auth::backend_url();
    format!("{}{ASKPASS_ROUTE}", base.trim_end_matches('/'))
}

/// Whether an `-O check` found socket `sock` dead ("Connection refused":
/// nothing listens on it).
fn stale_socket(stderr: &str, sock: &Path) -> bool {
    stderr.lines().any(|line| {
        let refused = line.trim().strip_prefix("Control socket connect(");
        let path = refused.and_then(|rest| rest.strip_suffix("): Connection refused"));
        path.is_some_and(|path| Path::new(path) == sock)
    })
}

/// Creates `dir` (mode 0700) when missing. An existing one must be
/// [private](is_private_dir): the `/tmp` fallback lies in a shared
/// directory.
#[cfg(unix)]
pub(super) fn ensure_private_dir(dir: &Path) -> Result<(), RemoteError> {
    use std::os::unix::fs::DirBuilderExt;
    let shown = dir.display();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| RemoteError::Io(format!("Couldn't create {shown}: {e}")))?;
    if is_private_dir(dir) {
        Ok(())
    } else {
        Err(RemoteError::Io(format!(
            "Fleetify won't keep ssh connections in {shown}: the folder must be yours and private (chmod 700)."
        )))
    }
}

/// Whether `dir` is a directory of this user that nobody else can open.
/// A link isn't followed: one planted in /tmp doesn't pass.
#[cfg(unix)]
pub(super) fn is_private_dir(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid has no preconditions and can't fail.
    let uid = unsafe { libc::getuid() };
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}

#[cfg(not(unix))]
pub(super) fn ensure_private_dir(dir: &Path) -> Result<(), RemoteError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| RemoteError::Io(format!("Couldn't create {}: {e}", dir.display())))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_the_checked_socket_refusing_is_stale() {
        let sock = Path::new("/tmp/fleetify-1000/0a1b");
        let refused = "Control socket connect(/tmp/fleetify-1000/0a1b): Connection refused\n";
        assert!(stale_socket(refused, sock));
        let missing = "Control socket connect(/tmp/fleetify-1000/0a1b): No such file or directory";
        assert!(!stale_socket(missing, sock));
        let elsewhere = "Control socket connect(/home/me/.ssh/0a1b): Connection refused";
        assert!(!stale_socket(elsewhere, sock));
        let sibling = "Control socket connect(/tmp/fleetify-1000/ffff): Connection refused";
        assert!(!stale_socket(sibling, sock));
    }
}
