//! The probe: one `sh -s` script sent over a connection that reports what
//! the server has: its OS, architecture, login shell, home and login
//! `PATH`, and for each CLI agent in the catalog whether it is installed
//! there, its version, and whether it is signed in, by the agent's own
//! status command where it has one ([`cli_auth::status_probe_for`]).
//!
//! Every value comes back on a line of its own as `@@FLEETIFY key=value`;
//! anything else the server prints (a MOTD, a chatty `.bashrc`) is ignored,
//! but text the login shell prints before the script starts is noted
//! (`login_noise`): it would reach an agent's stdout too.
//!
//! Before each turn on a server, a shorter run of the same script checks
//! one agent and the session's folder ([`check_script`], [`TurnCheck`]).
//! The login shell only parses `sh -s`, so a csh or fish login shell
//! doesn't matter.
//!
//! A server that answers as Windows (its shell says `sh` isn't a command,
//! or `sh` runs under MSYS) or answers nothing readable gets a second
//! stage: the same questions in PowerShell ([`super::win::probe`]), whose
//! values decide whatever the server's display language. A Linux or macOS
//! server never runs it.

use std::collections::HashMap;

use serde::Serialize;

use super::errors::RemoteError;
use super::manager::CmdOutput;
use super::platform::WinLogin;
use super::ssh_cmd::{sh_quote, SshDest};
use super::ssh_proc::{Ssh, SSH_FAILED};
use super::win;
use crate::providers::cli_auth::{self, StatusProbe};
use crate::providers::list_cli_agents;

/// What the probe runs on the server; the script comes on its stdin.
const PROBE_CMD: &str = "sh -s";
/// What starts every line that carries a value.
const VALUE_MARK: &str = "@@FLEETIFY ";
/// The line the script's own output starts with.
const START_MARK: &str = "@@FLEETIFY start=1";
/// Catalog agents left out: the Antigravity SDK's binary is `python3`,
/// which says nothing about the SDK.
const NOT_PROBED: &[&str] = &["antigravity-sdk"];
/// Longest one CLI call (or the login shell) may run before it is stopped.
pub(super) const CALL_SECS: u32 = 5;
/// How long into the probe CLI calls still start; after it the agents left
/// are only looked up, so the probe ends well inside its limit.
pub(super) const BUDGET_SECS: u32 = 15;

/// The script's fixed start, after `fl_call` and `fl_budget` are set
/// ([`script_with`]). `sh -s` reads the script from stdin as it runs it, so
/// it all sits in one `{ … } </dev/null` group, read whole before it runs:
/// no command can eat the rest. The first line is empty, in case the
/// server's own output ended without a newline.
///
/// `fl_lim` stops a call after `fl_call` seconds, with a KILL a second
/// after the TERM in case it ignores that: through `timeout` where it
/// exists (busybox's `command -v` names its applet, not a file), else with
/// a watchdog of its own (macOS has no `timeout`), which takes its `sleep`
/// with it when it is called off. `fl_say start 1` marks where the script's
/// own output begins: anything but whitespace before it is the login
/// shell's. `fl_time` says whether `fl_budget`
/// seconds have yet to pass since the start; without a usable `date` there
/// is no budget.
///
/// The login shell's `PATH` is fenced, as its startup files may print, and
/// this shell's `PATH` stands in when it gives none. `fl_agent ID BINARY
/// [STATUS ARGS…]` reports one agent, with that `PATH`: where the binary
/// is, then, while the budget lasts, the first line of its `--version` and
/// its status command's output and errors on one line. The calls follow,
/// then [`SCRIPT_END`].
const SCRIPT_START: &str = r#"{
printf '\n'
fl_say() { printf '@@FLEETIFY %s=%s\n' "$1" "$2"; }
fl_say start 1
fl_line() { LC_ALL=C tr '\r\n' '  '; }
fl_start=$(date +%s 2>/dev/null)
case $fl_start in ''|*[!0-9]*) fl_start= ;; esac
fl_time() {
	[ -n "$fl_start" ] || return 0
	fl_now=$(date +%s 2>/dev/null)
	case $fl_now in ''|*[!0-9]*) return 0 ;; esac
	[ $((fl_now - fl_start)) -lt "$fl_budget" ]
}
fl_t=$(command -v timeout 2>/dev/null) fl_k=
if [ -n "$fl_t" ]; then
	if "$fl_t" -k 1 1 true 2>/dev/null; then fl_k=1
	elif "$fl_t" 1 true 2>/dev/null; then fl_k=0
	fi
fi
fl_lim() {
	case $fl_k in
	1) "$fl_t" -k 1 "$fl_call" "$@" ;;
	0) "$fl_t" "$fl_call" "$@" ;;
	*)
		"$@" &
		fl_pid=$!
		(
			trap 'kill "$fl_s" 2>/dev/null; exit 0' TERM
			sleep "$fl_call" &
			fl_s=$!
			wait "$fl_s"
			kill -TERM "$fl_pid"
			sleep 1 &
			fl_s=$!
			wait "$fl_s"
			kill -KILL "$fl_pid"
		) >/dev/null 2>&1 &
		fl_dog=$!
		wait "$fl_pid"
		fl_rc=$?
		kill "$fl_dog" 2>/dev/null
		return "$fl_rc" ;;
	esac
}
fl_os=$(uname -s 2>/dev/null) fl_ver=
case $fl_os in
Darwin) fl_ver=$(sw_vers -productVersion 2>/dev/null) ;;
*)
	for fl_f in /etc/os-release /usr/lib/os-release; do
		if [ -r "$fl_f" ]; then
			fl_ver=$(LC_ALL=C sed -e '/^PRETTY_NAME=/!d' -e 's/^PRETTY_NAME=//' -e 's/^"\(.*\)"$/\1/' -e "s/^'\(.*\)'\$/\1/" "$fl_f" | head -n 1)
			break
		fi
	done ;;
esac
fl_say os "$fl_os${fl_ver:+ $fl_ver}"
fl_say arch "$(uname -m 2>/dev/null)"
fl_say shell "${SHELL-}"
fl_say home "${HOME-}"
fl_path=
case ${SHELL-} in
/*) fl_path=$(fl_lim "$SHELL" -lic 'printf "@@PATH@@%s@@END@@" "$PATH"' </dev/null 2>/dev/null | LC_ALL=C sed -n 's/.*@@PATH@@\(.*\)@@END@@.*/\1/p' | head -n 1) ;;
esac
[ -n "$fl_path" ] || fl_path=$PATH
fl_say path "$fl_path"
fl_agent() {
	fl_id=$1 fl_bin=$2
	shift 2
	fl_p=$(PATH=$fl_path; command -v "$fl_bin" 2>/dev/null)
	case $fl_p in
	/*) ;;
	*) return 0 ;;
	esac
	fl_say "bin.$fl_id" "$fl_p"
	fl_time || return 0
	fl_v=$( (PATH=$fl_path; export PATH; fl_lim "$fl_p" --version) 2>/dev/null | head -n 1 | fl_line)
	[ -z "$fl_v" ] || fl_say "ver.$fl_id" "$fl_v"
	if [ $# -gt 0 ] && fl_time; then
		fl_a=$( (PATH=$fl_path; export PATH; fl_lim "$fl_p" "$@") 2>&1 )
		fl_rc=$?
		fl_say "auth.$fl_id" "$(printf '%s\n' "$fl_a" | fl_line)"
		fl_say "authrc.$fl_id" "$fl_rc"
	fi
}
"#;

const SCRIPT_END: &str = "} </dev/null\nexit 0\n";

/// What kind of system answered the probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Posix,
    /// Windows: PowerShell answered, or its shell couldn't run `sh`.
    Windows,
    /// It printed no values.
    Unknown,
}

/// One CLI agent on the server. `path`: the binary's absolute path, none
/// when it isn't installed; `signed_in`: none when the agent can't say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AgentProbe {
    pub provider_id: String,
    pub binary: String,
    pub path: Option<String>,
    pub version: Option<String>,
    pub signed_in: Option<bool>,
}

/// What the probe found on a Windows server, besides what every server
/// reports. `login`: the shell sshd runs commands through; `full_language`:
/// PowerShell runs in Full Language mode, without which Fleetify can run
/// nothing there; `git`: `git.exe`'s path; `git_bash`: Git for Windows'
/// `bash.exe`, when it has one; `launch`: how each installed agent is
/// started without a shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WindowsProbe {
    pub login: WinLogin,
    pub ps_version: String,
    pub full_language: bool,
    pub git: Option<String>,
    pub git_bash: Option<String>,
    pub launch: Vec<WinLaunch>,
}

/// How an agent on a Windows server starts: `program` (its `.exe`, or
/// `node.exe` for an npm shim) with `entry` (the shim's script) first
/// among its arguments, when there is one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WinLaunch {
    pub provider_id: String,
    pub program: String,
    pub entry: Option<String>,
}

/// What a probe found. `path`: the `PATH` a login session gets;
/// `probed_at`: RFC 3339. An `Unknown` server fills in only the platform.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProbeResult {
    pub platform: Platform,
    pub os: String,
    pub arch: String,
    pub shell: String,
    pub home: String,
    pub path: String,
    pub agents: Vec<AgentProbe>,
    pub probed_at: String,
    /// The login shell printed text before the script started, which would
    /// garble an agent's output. Left out of the JSON when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub login_noise: bool,
    /// What only a Windows server reports. Left out of the JSON elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsProbe>,
}

impl ProbeResult {
    /// A server that told nothing but what it is.
    fn bare(platform: Platform, probed_at: String) -> Self {
        Self {
            platform,
            os: String::new(),
            arch: String::new(),
            shell: String::new(),
            home: String::new(),
            path: String::new(),
            agents: Vec::new(),
            probed_at,
            login_noise: false,
            windows: None,
        }
    }
}

/// What the check before a turn found ([`check_script`]): the server, its
/// login `PATH`, the turn's agent (none when it has no CLI, or the check
/// had no time left for it), and whether the folder exists (none when the
/// server didn't say). `windows`: what a Windows server reports besides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnCheck {
    pub platform: Platform,
    pub login_noise: bool,
    pub home: String,
    pub path: String,
    pub agent: Option<AgentProbe>,
    pub workdir_exists: Option<bool>,
    pub windows: Option<WindowsProbe>,
}

/// `(provider_id, binary)` for every CLI agent in the catalog the probe
/// looks for.
pub fn probe_agents() -> Vec<(&'static str, &'static str)> {
    list_cli_agents()
        .into_iter()
        .filter(|spec| !NOT_PROBED.contains(&spec.id))
        .map(|spec| (spec.id, spec.bin))
        .collect()
}

/// The script that reports the server and `agents` (`(provider_id,
/// binary)`). An agent whose id or binary isn't a plain name, or whose
/// status command has an argument that isn't a plain word, is left out:
/// they come from the static catalog, so that is a catalog bug, never a
/// reason to put shell syntax in the script.
pub fn probe_script(agents: &[(&str, &str)]) -> String {
    script_with(agents, CALL_SECS, BUDGET_SECS)
}

/// The check before a turn: the probe's script for `agent` alone
/// (`(provider_id, binary)`; none for an agent without a CLI), which also
/// says whether `workdir` is a folder on the server.
pub fn check_script(agent: Option<(&str, &str)>, workdir: &str) -> String {
    let agents: Vec<(&str, &str)> = agent.into_iter().collect();
    let mut script = script_body(&agents, CALL_SECS, BUDGET_SECS);
    script.push_str(&format!(
        "[ -d {} ] && fl_say dir yes || fl_say dir no\n",
        sh_quote(workdir)
    ));
    script.push_str(SCRIPT_END);
    script
}

/// [`probe_script`] with each CLI call stopped after `call_secs` and calls
/// starting only in the first `budget_secs` of the probe.
fn script_with(agents: &[(&str, &str)], call_secs: u32, budget_secs: u32) -> String {
    let mut script = script_body(agents, call_secs, budget_secs);
    script.push_str(SCRIPT_END);
    script
}

/// [`script_with`] without its end, for a caller that adds lines.
fn script_body(agents: &[(&str, &str)], call_secs: u32, budget_secs: u32) -> String {
    let mut script = format!("fl_call={call_secs} fl_budget={budget_secs}\n{SCRIPT_START}");
    for &(id, bin) in agents {
        let status = cli_auth::status_probe_for(id).map_or(&[][..], |probe| status_args(&probe));
        if !(plain_name(id) && plain_name(bin) && status.iter().all(|arg| plain_word(arg))) {
            tracing::warn!(agent = id, "remote: probe skips an agent with an odd name");
            continue;
        }
        script.push_str("fl_agent");
        for word in [id, bin].iter().chain(status) {
            script.push_str(" '");
            script.push_str(word);
            script.push('\'');
        }
        script.push('\n');
    }
    script
}

/// What the probe's run left: the exit `status`, its output and its errors.
/// `agents`: the ones [`probe_script`] got, in the order they are reported.
pub fn parse_probe(
    status: i32,
    stdout: &str,
    stderr: &str,
    agents: &[(&str, &str)],
) -> ProbeResult {
    let probed_at = chrono::Utc::now().to_rfc3339();
    if status != 0 && stderr.contains("is not recognized") {
        return ProbeResult::bare(Platform::Windows, probed_at);
    }
    let values = values_of(stdout);
    if values.is_empty() {
        return ProbeResult::bare(Platform::Unknown, probed_at);
    }
    let value = |key: &str| values.get(key).copied().unwrap_or_default().to_owned();
    // `sh` ran under MSYS or Cygwin (Git for Windows' tools on `PATH`, or
    // a `bash.exe` login shell): the server is Windows all the same.
    let os = value("os");
    if ["MINGW", "MSYS", "CYGWIN"]
        .iter()
        .any(|prefix| os.starts_with(prefix))
    {
        return ProbeResult::bare(Platform::Windows, probed_at);
    }
    ProbeResult {
        platform: Platform::Posix,
        os,
        arch: value("arch"),
        shell: value("shell"),
        home: value("home"),
        path: value("path"),
        agents: agents_of(&values, agents),
        probed_at,
        login_noise: login_noise(stdout),
        windows: None,
    }
}

/// What `values` say of each of `agents`: where it is, its version, and
/// whether it is signed in.
pub(super) fn agents_of(values: &HashMap<&str, &str>, agents: &[(&str, &str)]) -> Vec<AgentProbe> {
    let found = |key: String| {
        let value = values.get(key.as_str()).filter(|v| !v.is_empty());
        value.map(|v| (*v).to_owned())
    };
    agents
        .iter()
        .map(|&(id, bin)| AgentProbe {
            provider_id: id.to_owned(),
            binary: bin.to_owned(),
            path: found(format!("bin.{id}")),
            version: found(format!("ver.{id}")),
            signed_in: cli_auth::status_probe_for(id).and_then(|probe| {
                let out = values.get(format!("auth.{id}").as_str())?;
                let code = values
                    .get(format!("authrc.{id}").as_str())
                    .and_then(|rc| rc.trim().parse::<i32>().ok());
                cli_auth::parse_status_output(&probe, out, "", code)
            }),
        })
        .collect()
}

/// Each `@@FLEETIFY key=value` line of `stdout`, by key.
pub(super) fn values_of(stdout: &str) -> HashMap<&str, &str> {
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix(VALUE_MARK)?.split_once('='))
        .map(|(key, value)| (key, value.trim()))
        .collect()
}

/// Whether anything but whitespace comes before the script's start mark:
/// the login shell printed it. False when there is no mark.
pub fn login_noise(stdout: &str) -> bool {
    stdout
        .find(START_MARK)
        .is_some_and(|at| stdout[..at].chars().any(|c| !c.is_whitespace()))
}

/// What the check before a turn left: the exit `status`, its output and
/// its errors. `agent`: the one [`check_script`] got.
pub fn parse_check(
    status: i32,
    stdout: &str,
    stderr: &str,
    agent: Option<(&str, &str)>,
) -> TurnCheck {
    let agents: Vec<(&str, &str)> = agent.into_iter().collect();
    let probe = parse_probe(status, stdout, stderr, &agents);
    turn_check(probe, stdout)
}

/// The check before a turn, from the probe its script's `stdout` makes and
/// the `dir` value.
fn turn_check(probe: ProbeResult, stdout: &str) -> TurnCheck {
    let workdir_exists = match values_of(stdout).get("dir").copied() {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    };
    TurnCheck {
        platform: probe.platform,
        login_noise: probe.login_noise,
        home: probe.home,
        path: probe.path,
        agent: probe.agents.into_iter().next(),
        workdir_exists,
        windows: probe.windows,
    }
}

/// Probes `dest` through `ssh` (over its master, when it has one), with
/// ssh's questions under connection `id`. Only ssh failing is an error: a
/// server that can't run the script answers too, as `Windows` or
/// `Unknown`.
pub(super) async fn run_probe(
    ssh: &Ssh,
    id: &str,
    dest: &SshDest,
    interactive: bool,
) -> Result<ProbeResult, RemoteError> {
    let agents = probe_agents();
    let script = probe_script(&agents).into_bytes();
    let limit = ssh.cfg.probe_wait;
    let out = ssh
        .exec(id, dest, PROBE_CMD, Some(script), limit, interactive)
        .await?;
    let first = read_output(&out, dest, &agents)?;
    if first.platform == Platform::Posix {
        return Ok(first);
    }
    let script = win::probe::probe_script(&agents).into_bytes();
    let line = win::stdin_line(WinLogin::Cmd);
    let out = ssh
        .exec(id, dest, &line, Some(script), limit, interactive)
        .await?;
    windows_or(first, &out, dest, &agents)
}

/// The check before a turn on `dest`, over connection `id`'s master,
/// asking nothing ([`check_script`]). Only ssh failing is an error. `hint`:
/// the platform the last probe found; a Windows server is checked in
/// PowerShell first, and in `sh` only when that answers nothing.
pub(super) async fn run_check(
    ssh: &Ssh,
    id: &str,
    dest: &SshDest,
    agent: Option<(&str, &str)>,
    workdir: &str,
    hint: Option<Platform>,
) -> Result<TurnCheck, RemoteError> {
    let windows = hint == Some(Platform::Windows);
    if windows {
        if let Some(check) = run_windows_check(ssh, id, dest, agent, workdir).await? {
            return Ok(check);
        }
    }
    let script = check_script(agent, workdir).into_bytes();
    let limit = ssh.cfg.probe_wait;
    let out = ssh
        .exec(id, dest, PROBE_CMD, Some(script), limit, false)
        .await?;
    if out.status == SSH_FAILED {
        return Err(RemoteError::from_ssh(&out.stderr, &dest.label()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let first = parse_check(out.status, &stdout, &out.stderr, agent);
    if first.platform == Platform::Posix || windows {
        return Ok(first);
    }
    let check = run_windows_check(ssh, id, dest, agent, workdir).await?;
    Ok(check.unwrap_or(first))
}

/// The check before a turn in PowerShell ([`win::probe::check_script`]):
/// none when the server answered nothing readable.
async fn run_windows_check(
    ssh: &Ssh,
    id: &str,
    dest: &SshDest,
    agent: Option<(&str, &str)>,
    workdir: &str,
) -> Result<Option<TurnCheck>, RemoteError> {
    let agents: Vec<(&str, &str)> = agent.into_iter().collect();
    let script = win::probe::check_script(agent, workdir).into_bytes();
    let line = win::stdin_line(WinLogin::Cmd);
    let limit = ssh.cfg.probe_wait;
    let out = ssh
        .exec(id, dest, &line, Some(script), limit, false)
        .await?;
    if out.status == SSH_FAILED {
        return Err(RemoteError::from_ssh(&out.stderr, &dest.label()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let probe = win::probe::parse(out.status, &stdout, &agents);
    Ok(probe.map(|probe| turn_check(probe, &stdout)))
}

/// [`run_probe`] with ssh's questions put to the user under `id`
/// ([`Ssh::exec_asking`]): the time they take doesn't count, and one they
/// turn down ends the probe as Cancelled.
pub(super) async fn run_probe_asking(
    ssh: &Ssh,
    id: &str,
    dest: &SshDest,
) -> Result<ProbeResult, RemoteError> {
    let agents = probe_agents();
    let script = probe_script(&agents).into_bytes();
    let limit = ssh.cfg.probe_wait;
    let out = ssh
        .exec_asking(id, dest, PROBE_CMD, Some(script), limit)
        .await?;
    let first = read_output(&out, dest, &agents)?;
    if first.platform == Platform::Posix {
        return Ok(first);
    }
    let script = win::probe::probe_script(&agents).into_bytes();
    let line = win::stdin_line(WinLogin::Cmd);
    let out = ssh
        .exec_asking(id, dest, &line, Some(script), limit)
        .await?;
    windows_or(first, &out, dest, &agents)
}

/// The probe's answer, or ssh's failure (only exit 255 is one).
fn read_output(
    out: &CmdOutput,
    dest: &SshDest,
    agents: &[(&str, &str)],
) -> Result<ProbeResult, RemoteError> {
    if out.status == SSH_FAILED {
        return Err(RemoteError::from_ssh(&out.stderr, &dest.label()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(parse_probe(out.status, &stdout, &out.stderr, agents))
}

/// The probe's second stage, in PowerShell: what its output says of a
/// Windows server, else `first`, stage 1's answer. Its login is always cmd:
/// it reads values, not an exit status. Only ssh failing is an error.
fn windows_or(
    first: ProbeResult,
    out: &CmdOutput,
    dest: &SshDest,
    agents: &[(&str, &str)],
) -> Result<ProbeResult, RemoteError> {
    if out.status == SSH_FAILED {
        return Err(RemoteError::from_ssh(&out.stderr, &dest.label()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(win::probe::parse(out.status, &stdout, agents).unwrap_or(first))
}

pub(super) fn status_args(probe: &StatusProbe) -> &'static [&'static str] {
    match *probe {
        StatusProbe::JsonBool { args, .. }
        | StatusProbe::Text { args, .. }
        | StatusProbe::ExitCode { args, .. }
        | StatusProbe::JsonItems { args, .. } => args,
    }
}

/// Letters, digits, `.`, `_` and `-` only, and not empty: nothing a shell
/// reads as syntax, even unquoted.
pub(super) fn plain_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A plain word that starts with a letter or digit, so `command -v` can't
/// take it for an option.
pub(super) fn plain_name(word: &str) -> bool {
    plain_word(word) && word.as_bytes()[0].is_ascii_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::list_cli_agents;
    #[cfg(unix)]
    use std::time::Duration;

    #[test]
    fn probe_output_is_parsed_and_noise_is_ignored() {
        let out = "Welcome to Ubuntu!\n@@FLEETIFY os=Linux Ubuntu 24.04.1 LTS\n@@FLEETIFY arch=x86_64\n@@FLEETIFY shell=/bin/bash\n@@FLEETIFY home=/home/ubuntu\n@@FLEETIFY path=/home/ubuntu/.nvm/versions/node/v22/bin:/usr/bin\n@@FLEETIFY bin.claude-code=/home/ubuntu/.nvm/versions/node/v22/bin/claude\n@@FLEETIFY ver.claude-code=2.1.332 (Claude Code)\n@@FLEETIFY auth.claude-code={\"loggedIn\":true,\"authMethod\":\"claude.ai\"}\n@@FLEETIFY bin.codex-cli=/usr/bin/codex\n@@FLEETIFY auth.codex-cli=Not logged in\n";
        let agents = [
            ("claude-code", "claude"),
            ("codex-cli", "codex"),
            ("opencode", "opencode"),
        ];
        let p = parse_probe(0, out, "", &agents);
        assert_eq!(p.platform, Platform::Posix);
        assert_eq!(p.os, "Linux Ubuntu 24.04.1 LTS");
        assert_eq!(p.arch, "x86_64");
        assert_eq!(p.shell, "/bin/bash");
        assert_eq!(p.home, "/home/ubuntu");
        assert_eq!(p.path, "/home/ubuntu/.nvm/versions/node/v22/bin:/usr/bin");
        let claude = &p.agents[0];
        assert_eq!(
            (claude.provider_id.as_str(), claude.binary.as_str()),
            ("claude-code", "claude")
        );
        assert_eq!(
            claude.path.as_deref(),
            Some("/home/ubuntu/.nvm/versions/node/v22/bin/claude")
        );
        assert_eq!(claude.signed_in, Some(true));
        assert_eq!(claude.version.as_deref(), Some("2.1.332 (Claude Code)"));
        assert_eq!(p.agents[1].path.as_deref(), Some("/usr/bin/codex"));
        assert_eq!(p.agents[1].version, None);
        assert_eq!(p.agents[1].signed_in, Some(false));
        assert_eq!(p.agents[2].path, None);
        assert_eq!(p.agents[2].signed_in, None);
        assert!(chrono::DateTime::parse_from_rfc3339(&p.probed_at).is_ok());
    }

    #[test]
    fn a_windows_server_is_recognised_not_mistaken_for_an_empty_linux_box() {
        let p = parse_probe(
            1,
            "",
            "'sh' is not recognized as an internal or external command,\r\noperable program or batch file.\r\n",
            &[],
        );
        assert_eq!(p.platform, Platform::Windows);
        // PowerShell as the login shell says it in other words.
        let p = parse_probe(
            1,
            "",
            "sh : The term 'sh' is not recognized as the name of a cmdlet, function, script file, or operable program.\r\n",
            &[("claude-code", "claude")],
        );
        assert_eq!((p.platform, p.os.as_str()), (Platform::Windows, ""));
        assert!(p.agents.is_empty(), "{:?}", p.agents);
    }

    #[test]
    fn output_without_values_is_unknown() {
        let p = parse_probe(
            1,
            "",
            "fake ssh: the server can't run sh -s\n",
            &[("claude-code", "claude")],
        );
        assert_eq!(p.platform, Platform::Unknown);
        assert!(p.agents.is_empty(), "{:?}", p.agents);
        let p = parse_probe(0, "Welcome!\n", "", &[]);
        assert_eq!(p.platform, Platform::Unknown);
    }

    #[test]
    fn every_cli_agent_but_the_sdk_is_probed() {
        let agents = probe_agents();
        assert!(agents.contains(&("claude-code", "claude")), "{agents:?}");
        assert!(agents.contains(&("codex-cli", "codex")), "{agents:?}");
        assert!(agents.iter().all(|(id, _)| *id != "antigravity-sdk"));
        assert_eq!(agents.len(), list_cli_agents().len() - 1);
        // None of them is refused on the way into the script.
        let script = probe_script(&agents);
        for (id, bin) in &agents {
            assert!(script.contains(&format!("'{id}' '{bin}'")), "{id}");
        }
    }

    #[test]
    fn only_plain_names_enter_the_script() {
        let script = probe_script(&[
            ("x'; rm -rf ~; '", "claude"),
            ("ok", "$(reboot)"),
            ("flag", "-rf"),
            ("spaced", "a b"),
            ("", "empty"),
        ]);
        for bad in ["rm -rf", "reboot", "-rf'", "a b", "'empty'"] {
            assert!(!script.contains(bad), "{bad:?} got into the script");
        }
    }

    /// Where the probe script runs here, as a server would run it: `sh`
    /// reads it from stdin, with `home` as HOME, `shell` as the login shell
    /// and `path` (else this process's) as PATH.
    #[cfg(unix)]
    struct Here<'a> {
        sh: &'a [&'a str],
        home: &'a std::path::Path,
        shell: &'a str,
        path: Option<&'a str>,
    }

    #[cfg(unix)]
    impl Here<'_> {
        /// Runs `script`, which reports `agents`. In a session of its own,
        /// as sshd starts a command: an interactive shell with a terminal to
        /// take would stop for it.
        async fn probe(&self, script: &str, agents: &[(&str, &str)]) -> ProbeResult {
            use std::process::Stdio;
            use tokio::io::AsyncWriteExt;
            let mut sh = fleetify_core::process::tokio_command(self.sh[0]);
            sh.args(&self.sh[1..])
                .env("HOME", self.home)
                .env("SHELL", self.shell)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if let Some(path) = self.path {
                sh.env("PATH", path);
            }
            // SAFETY: setsid is async-signal-safe and touches no memory.
            unsafe {
                sh.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
            let mut child = sh.spawn().expect("the shell runs");
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(script.as_bytes()).await.unwrap();
            drop(stdin);
            let out = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
                .await
                .expect("the probe finishes")
                .unwrap();
            parse_probe(
                out.status.code().unwrap_or(-1),
                &String::from_utf8_lossy(&out.stdout),
                &String::from_utf8_lossy(&out.stderr),
                agents,
            )
        }
    }

    /// `sh -s`, as most servers run the probe.
    #[cfg(unix)]
    const SH: &[&str] = &["/bin/sh", "-s"];

    /// A CLI that hangs on everything and ignores the polite TERM.
    #[cfg(unix)]
    const HUNG_CLI: &str = "#!/bin/sh\ntrap '' TERM\nwhile :; do sleep 1; done\n";

    /// Where `program` is on this machine's PATH.
    #[cfg(unix)]
    fn which(program: &str) -> Option<std::path::PathBuf> {
        let out = fleetify_core::process::command("/bin/sh")
            .args(["-c", r#"command -v "$1""#, "sh", program])
            .output()
            .ok()?;
        let found = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (out.status.success() && found.starts_with('/')).then(|| found.into())
    }

    /// `dirs` before this process's PATH.
    #[cfg(unix)]
    fn path_with(dirs: &[&std::path::Path]) -> String {
        let mut path: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
        path.push(std::env::var("PATH").unwrap());
        path.join(":")
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_probe_script_runs_under_a_real_sh() {
        use crate::services::remote::testing::write_script;
        let home = tempfile::tempdir().unwrap();
        // The login profile prints and puts a directory on PATH whose agent
        // only the login shell finds.
        let login_bin = home.path().join("login-bin");
        std::fs::create_dir(&login_bin).unwrap();
        let agent = write_script(
            &login_bin,
            "fleetify-probe-test-agent",
            "#!/bin/sh\necho 'agent 1.0'\necho 'more about it'\n",
        );
        std::fs::write(
            home.path().join(".profile"),
            format!("echo welcome\nPATH={}:$PATH\n", login_bin.display()),
        )
        .unwrap();
        let agents = [
            ("fake", "definitely-not-installed"),
            ("login-only", "fleetify-probe-test-agent"),
        ];
        let here = Here {
            sh: SH,
            home: home.path(),
            shell: "/bin/sh",
            path: None,
        };
        let p = here.probe(&probe_script(&agents), &agents).await;
        assert_eq!(p.platform, Platform::Posix, "{p:?}");
        assert_eq!(p.home, home.path().to_str().unwrap());
        assert_eq!(p.shell, "/bin/sh");
        assert!(!p.arch.is_empty(), "{p:?}");
        assert!(!p.os.is_empty(), "{p:?}");
        assert!(
            p.path.starts_with(&format!("{}:", login_bin.display())),
            "{}",
            p.path
        );
        assert_eq!(p.agents[0].path, None);
        assert_eq!(p.agents[1].path.as_deref(), agent.to_str());
        assert_eq!(p.agents[1].version.as_deref(), Some("agent 1.0"));
        assert_eq!(p.agents[1].signed_in, None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_login_shell_that_hangs_leaves_the_current_path() {
        use crate::services::remote::testing::write_script;
        let home = tempfile::tempdir().unwrap();
        // Ignores the polite TERM, as an interactive shell does.
        let shell = write_script(home.path(), "hanging-shell", HUNG_CLI);
        let here = Here {
            sh: SH,
            home: home.path(),
            shell: shell.to_str().unwrap(),
            path: None,
        };
        let started = std::time::Instant::now();
        let p = here.probe(&probe_script(&[]), &[]).await;
        assert_eq!(p.platform, Platform::Posix, "{p:?}");
        assert_eq!(p.path, std::env::var("PATH").unwrap());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// Probes for one hung CLI with `sh` reading the script and `path` as
    /// PATH, the calls cut off after a second: the CLI's report, and how long
    /// the probe took.
    #[cfg(unix)]
    async fn probe_a_hung_cli(
        sh: &[&str],
        home: &std::path::Path,
        path: &str,
    ) -> (AgentProbe, Duration) {
        let agents = [("hung", "hung-cli")];
        let here = Here {
            sh,
            home,
            shell: "/nonexistent",
            path: Some(path),
        };
        let started = std::time::Instant::now();
        let p = here.probe(&script_with(&agents, 1, 15), &agents).await;
        assert_eq!(p.platform, Platform::Posix, "{p:?}");
        (p.agents[0].clone(), started.elapsed())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn busybox_cuts_off_a_hung_cli_too() {
        use crate::services::remote::testing::write_script;
        // Its `command -v timeout` names the applet, not a file.
        let Some(busybox) = which("busybox") else {
            return;
        };
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let cli = write_script(&bin, "hung-cli", HUNG_CLI);
        let sh = [busybox.to_str().unwrap(), "sh", "-s"];
        let (hung, took) = probe_a_hung_cli(&sh, home.path(), &path_with(&[&bin])).await;
        assert_eq!(hung.path.as_deref(), cli.to_str());
        assert_eq!(hung.version, None);
        // A second, a KILL a second later, and the CLI's last `sleep 1`.
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn without_timeout_a_hung_cli_is_cut_off_all_the_same() {
        use crate::services::remote::testing::write_script;
        // As on macOS: the tools the script needs, but no `timeout`.
        let home = tempfile::tempdir().unwrap();
        let tools = home.path().join("tools");
        std::fs::create_dir(&tools).unwrap();
        for tool in ["uname", "sed", "head", "tr", "date", "sleep"] {
            let found = which(tool).unwrap_or_else(|| panic!("no {tool}"));
            std::os::unix::fs::symlink(found, tools.join(tool)).unwrap();
        }
        let bin = home.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let cli = write_script(&bin, "hung-cli", HUNG_CLI);
        let path = format!("{}:{}", tools.display(), bin.display());
        let (hung, took) = probe_a_hung_cli(SH, home.path(), &path).await;
        assert_eq!(hung.path.as_deref(), cli.to_str());
        assert_eq!(hung.version, None);
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn once_the_budget_is_spent_the_rest_stay_unknown() {
        use crate::services::remote::testing::write_script;
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let names = ["slow-1", "slow-2", "slow-3", "slow-4"];
        for name in names {
            let script = format!("#!/bin/sh\nsleep 1\necho '{name} 1.0'\n");
            write_script(&bin, name, &script);
        }
        let agents: Vec<(&str, &str)> = names.iter().map(|&n| (n, n)).collect();
        let path = path_with(&[&bin]);
        let here = Here {
            sh: SH,
            home: home.path(),
            shell: "/nonexistent",
            path: Some(&path),
        };
        let started = std::time::Instant::now();
        // Each `--version` takes a second; the budget is two.
        let p = here.probe(&script_with(&agents, 5, 2), &agents).await;
        let took = started.elapsed();
        assert_eq!(p.platform, Platform::Posix, "{p:?}");
        // The lookups all run.
        assert!(p.agents.iter().all(|a| a.path.is_some()), "{p:?}");
        assert_eq!(p.agents[0].version.as_deref(), Some("slow-1 1.0"));
        // The second may still fit, by the clock's whole seconds; the last
        // two never do.
        assert_eq!(p.agents[2].version, None, "{p:?}");
        assert_eq!(p.agents[3].version, None, "{p:?}");
        assert!(took < Duration::from_secs(5), "{took:?}");
    }
}
