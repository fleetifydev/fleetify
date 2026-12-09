//! The agent process: a clean PATH for it on Windows, and ending it with
//! everything it started.

/// Expand Windows `%VAR%` references using `lookup` (injected for testability).
/// Unknown / unterminated vars are left verbatim; `%%` collapses to a literal
/// `%`. Registry PATH values are `REG_EXPAND_SZ`, which `winreg` returns
/// unexpanded, so the canonical PATH must be expanded before use.
#[cfg(windows)]
pub(super) fn expand_windows_vars(s: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let name = &after[..j];
                match (name.is_empty(), lookup(name)) {
                    (true, _) => out.push('%'), // "%%" → literal %
                    (false, Some(v)) => out.push_str(&v),
                    (false, None) => {
                        // Unknown var: keep the literal `%NAME%`.
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                // No closing `%` — emit the remainder verbatim.
                out.push('%');
                out.push_str(after);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Assemble the canonical PATH: `node_dir` (if known) first, then Machine then
/// User entries, trimmed, with empty + case-insensitive-duplicate segments
/// dropped. Pure so the assembly is unit-testable without the registry.
#[cfg(windows)]
pub(super) fn clean_path(machine: &str, user: &str, node_dir: Option<&str>) -> String {
    let mut seen = std::collections::HashSet::<String>::new();
    let mut out: Vec<String> = Vec::new();
    for raw in node_dir
        .into_iter()
        .chain(machine.split(';'))
        .chain(user.split(';'))
    {
        let e = raw.trim();
        if e.is_empty() {
            continue;
        }
        if seen.insert(e.to_ascii_lowercase()) {
            out.push(e.to_string());
        }
    }
    out.join(";")
}

/// The PATH a *fresh* process gets: the Machine + User registry `Path`,
/// env-expanded, deduped, with Node's own directory ensured present. `None`
/// when both registry reads fail.
#[cfg(windows)]
pub(super) fn canonical_windows_path() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let read = |root, sub: &str| -> String {
        RegKey::predef(root)
            .open_subkey(sub)
            .ok()
            .and_then(|k| k.get_value::<String, _>("Path").ok())
            .unwrap_or_default()
    };
    let machine = read(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    );
    let user = read(HKEY_CURRENT_USER, "Environment");
    if machine.is_empty() && user.is_empty() {
        return None;
    }
    let lookup = |k: &str| std::env::var(k).ok();
    let machine = expand_windows_vars(&machine, lookup);
    let user = expand_windows_vars(&user, lookup);
    let node_dir = which::which("node")
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned()));
    Some(clean_path(&machine, &user, node_dir.as_deref()))
}

/// Hand a spawned CLI agent the user's *canonical* PATH (the Machine + User
/// registry PATH a fresh terminal gets) instead of the runtime PATH our deep
/// launch chain (npm → cross-env → tauri → cargo) bloats to ~17k chars / ~180
/// entries on a dev box. The agents' npm `.cmd` shims — and the agents' own
/// internal `chcp` / shell-outs — run under cmd.exe, which truncates a PATH
/// over 8191 chars and drops `node` / `git`, killing the agent at startup
/// ("ACP stream closed: 'node' is not recognized"). The canonical PATH (~2.5k
/// chars) carries node + System32 + git within the limit. No-op on non-Windows
/// (no cmd.exe PATH-length truncation) and when the registry read fails (the
/// child then keeps the inherited PATH — prior behaviour).
pub fn apply_clean_path(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        if let Some(path) = canonical_windows_path() {
            cmd.env("PATH", path);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// How long [`end_process_tree`] waits for what it killed to end.
const END_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// End `child` and everything it started. On Windows an agent installed as a
/// `.cmd` shim runs as cmd → powershell → node, and killing cmd (all that
/// `kill_on_drop` does) leaves the rest running. Closing the agent's stdin
/// should end it, and does from a console process, but inside the app such an
/// agent's node lived on until the app quit. `taskkill /T` ends the whole tree while
/// cmd still ties it together. Elsewhere the child is the agent itself, or a
/// launcher that was started in a process group of its own (npm's `copilot`),
/// which the agent it runs is in too: that whole group ends.
///
/// False when some of it may run on: it hadn't ended within [`END_TIMEOUT`],
/// or `taskkill` failed, and then the child isn't killed by itself either:
/// that would cut loose what it started.
pub(crate) async fn end_process_tree(child: &mut tokio::process::Child) -> bool {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let status =
            fleetify_core::process::tokio_command(format!(r"{root}\System32\taskkill.exe"))
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .await;
        if !status.is_ok_and(|status| status.success()) {
            return false;
        }
    }
    #[cfg(unix)]
    let group = child
        .id()
        .and_then(|pid| libc::pid_t::try_from(pid).ok())
        // SAFETY: plain integers, and neither call touches our memory. The
        // child hasn't been reaped (it still has its id), so `pid` is its own.
        .filter(|&pid| unsafe {
            libc::getpgid(pid) == pid && libc::killpg(pid, libc::SIGKILL) == 0
        });
    let _ = child.start_kill();
    let ended = async {
        let _ = child.wait().await;
        // What it started isn't ours to wait for, and may end later.
        #[cfg(unix)]
        if let Some(group) = group {
            // SAFETY: as above. Signal 0 only asks whether the group has a
            // process left.
            while unsafe { libc::killpg(group, 0) } == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
    };
    tokio::time::timeout(END_TIMEOUT, ended).await.is_ok()
}
