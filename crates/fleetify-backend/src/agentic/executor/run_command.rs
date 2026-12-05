//! The `run_command` tool: a shell command with captured, capped output
//! and its whole process tree killed when it is cancelled or times out.

use super::*;

pub(super) async fn exec_run_command(input: &Value, ws: &Workspace) -> Result<String> {
    let command = input
        .get("command")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `command`"))?;
    let cwd_rel = input.get("cwd").and_then(|v| v.as_str()).unwrap_or(".");
    let timeout_secs = input
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(60)
        .clamp(1, 300);

    let cwd = ws.resolve(cwd_rel)?;
    if !cwd.is_dir() {
        return Err(anyhow!("cwd `{}` is not a directory", cwd_rel));
    }

    let mut cmd = if cfg!(windows) {
        let mut c = fleetify_core::process::tokio_command("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = fleetify_core::process::tokio_command("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Belt and braces for the shell itself; `ProcessTree` below stops
        // what the shell started.
        .kill_on_drop(true);
    // Lead a process group of its own, so a timeout or Stop can kill what
    // the shell started (a dev server, a build), not just the shell.
    #[cfg(unix)]
    cmd.process_group(0);
    // cmd.exe truncates an inherited PATH over 8191 chars, after which not
    // even System32 programs are found; the dev launch chain grows PATH past
    // that. Give the shell the user's canonical PATH. No-op off Windows.
    crate::bridges::apply_clean_path(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| anyhow!("spawn failed: {e}"))?;
    // Declared after `child`, so it drops (and kills the tree) first, while
    // the shell is still unreaped and its pid still names the group.
    let tree = ProcessTree::new(child.id());
    let stdout = Arc::new(Mutex::new(Captured::default()));
    let stderr = Arc::new(Mutex::new(Captured::default()));
    let mut readers = Readers(Vec::with_capacity(2));
    if let Some(pipe) = child.stdout.take() {
        readers.0.push(tokio::spawn(capture(pipe, stdout.clone())));
    }
    if let Some(pipe) = child.stderr.take() {
        readers.0.push(tokio::spawn(capture(pipe, stderr.clone())));
    }

    // Wait for the shell, not for EOF on its pipes: a process it put in the
    // background keeps them open and would hold the call to the timeout.
    let status = match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()).await {
        Ok(status) => status.map_err(|e| anyhow!("command failed: {e}"))?,
        Err(_) => {
            drop(tree);
            readers.settle(Duration::from_millis(500)).await;
            let partial = render_output(&stdout.lock(), &stderr.lock());
            return Err(anyhow!(
                "command timed out after {timeout_secs}s; it and the processes it started were stopped\n{partial}"
            ));
        }
    };
    // The shell finished on its own: leave anything it deliberately put in
    // the background running, and give the pipes a moment to drain.
    tree.disarm();
    readers.settle(Duration::from_secs(1)).await;

    let mut s = render_output(&stdout.lock(), &stderr.lock());
    let code = status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "(signal)".into());
    let _ = writeln!(s, "exit code: {code}");
    Ok(s)
}

/// What `run_command` keeps of one output stream: the first
/// [`MAX_TOOL_OUTPUT`] bytes, plus a count of what it dropped after that.
#[derive(Default)]
pub(crate) struct Captured {
    pub(crate) bytes: Vec<u8>,
    pub(crate) dropped: usize,
}

impl Captured {
    fn push(&mut self, data: &[u8]) {
        let keep = MAX_TOOL_OUTPUT
            .saturating_sub(self.bytes.len())
            .min(data.len());
        self.bytes.extend_from_slice(&data[..keep]);
        self.dropped += data.len() - keep;
    }
}

/// Read `pipe` to EOF into `into`. Past the cap it keeps reading and
/// discards, so the child never blocks on a full pipe.
async fn capture(mut pipe: impl AsyncRead + Unpin, into: Arc<Mutex<Captured>>) {
    let mut chunk = vec![0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => into.lock().push(&chunk[..n]),
        }
    }
}

pub(crate) fn render_output(stdout: &Captured, stderr: &Captured) -> String {
    let mut s = String::new();
    for (label, stream) in [("stdout", stdout), ("stderr", stderr)] {
        if stream.bytes.is_empty() && stream.dropped == 0 {
            continue;
        }
        let text = String::from_utf8_lossy(&stream.bytes);
        let _ = writeln!(s, "{label}:");
        s.push_str(&text);
        if !text.ends_with('\n') {
            s.push('\n');
        }
        if stream.dropped > 0 {
            let _ = writeln!(
                s,
                "[{label} truncated: {} more bytes not shown]",
                stream.dropped
            );
        }
    }
    s
}

/// The pipe readers of one `run_command`. Dropping it aborts them, so a
/// background process that keeps a pipe open can't keep a task alive.
struct Readers(Vec<tokio::task::JoinHandle<()>>);

impl Readers {
    /// Wait up to `grace` for the readers to reach EOF.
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

/// Kills a `run_command` shell and every process it started when dropped,
/// unless disarmed first: on a timeout, and when the agent loop drops the
/// call because the user pressed Stop. `kill_on_drop` alone reaches only
/// the shell, and a build or dev server it started would keep running.
struct ProcessTree {
    pid: Option<u32>,
}

impl ProcessTree {
    fn new(pid: Option<u32>) -> Self {
        Self { pid }
    }

    /// The shell exited by itself; kill nothing.
    fn disarm(mut self) {
        self.pid = None;
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            kill_process_tree(pid);
        }
    }
}

/// The shell leads its own process group (`process_group(0)`), whose id is
/// its pid: signal the whole group.
#[cfg(unix)]
fn kill_process_tree(pid: u32) {
    let Ok(group) = libc::pid_t::try_from(pid) else {
        return;
    };
    // SAFETY: `killpg` takes plain integers and touches none of our memory.
    // The shell is not reaped yet (we only get here before `wait` returned),
    // so `group` still names the group it leads, not a recycled id.
    unsafe {
        libc::killpg(group, libc::SIGKILL);
    }
}

/// `taskkill /T` walks the child-process tree from the shell down.
#[cfg(windows)]
fn kill_process_tree(pid: u32) {
    let _ = fleetify_core::process::command("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
