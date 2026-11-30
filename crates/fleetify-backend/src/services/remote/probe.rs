//! The probe: one `sh -s` script sent over a connection that reports what
//! the server has: its OS, architecture, login shell, home and login
//! `PATH`, and for each CLI agent in the catalog whether it is installed
//! there, its version, and whether it is signed in, by the agent's own
//! status command where it has one ([`cli_auth::status_probe_for`]).
//!
//! Every value comes back on a line of its own as `@@FLEETIFY key=value`;
//! anything else the server prints (a MOTD, a chatty `.bashrc`) is ignored.
//! The login shell only parses `sh -s`, so a csh or fish login shell
//! doesn't matter, and a Windows server answers that `sh` "is not
//! recognized".

use std::collections::HashMap;

use serde::Serialize;

use super::errors::RemoteError;
use super::manager::CmdOutput;
use super::ssh_cmd::SshDest;
use super::ssh_proc::{Ssh, SSH_FAILED};
use crate::providers::cli_auth::{self, StatusProbe};
use crate::providers::list_cli_agents;

/// What the probe runs on the server; the script comes on its stdin.
const PROBE_CMD: &str = "sh -s";
/// What starts every line that carries a value.
const VALUE_MARK: &str = "@@FLEETIFY ";
/// Catalog agents left out: the Antigravity SDK's binary is `python3`,
/// which says nothing about the SDK.
const NOT_PROBED: &[&str] = &["antigravity-sdk"];

/// The script's fixed start. `sh -s` reads the script from stdin as it
/// runs it, so it all sits in one `{ … } </dev/null` group, read whole
/// before it runs: no command can eat the rest. The first line is empty, in
/// case the server's own output ended without a newline. Each CLI, and the
/// login shell, gets 5 seconds (and a KILL a second after a TERM it
/// ignores) where `timeout` exists; macOS has none. The login shell's
/// `PATH` is fenced, as its startup files may print, and this shell's
/// `PATH` stands in when it gives none. `fl_agent ID BINARY [STATUS ARGS…]`
/// reports one agent, with that `PATH`: where the binary is, the first line
/// of its `--version`, and its status command's output and errors on one
/// line. The calls follow, then [`SCRIPT_END`].
const SCRIPT_START: &str = r#"{
printf '\n'
fl_say() { printf '@@FLEETIFY %s=%s\n' "$1" "$2"; }
fl_line() { LC_ALL=C tr '\r\n' '  '; }
fl_t=$(command -v timeout 2>/dev/null) fl_k=
case $fl_t in
/*)
	if "$fl_t" -k 1 1 true 2>/dev/null; then fl_k=1
	elif "$fl_t" 1 true 2>/dev/null; then fl_k=0
	fi ;;
esac
fl_lim() {
	case $fl_k in
	1) "$fl_t" -k 1 5 "$@" ;;
	0) "$fl_t" 5 "$@" ;;
	*) "$@" ;;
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
	fl_v=$( (PATH=$fl_path; export PATH; fl_lim "$fl_p" --version) 2>/dev/null | head -n 1 | fl_line)
	[ -z "$fl_v" ] || fl_say "ver.$fl_id" "$fl_v"
	[ $# -eq 0 ] || fl_say "auth.$fl_id" "$( (PATH=$fl_path; export PATH; fl_lim "$fl_p" "$@") 2>&1 | fl_line)"
}
"#;

const SCRIPT_END: &str = "} </dev/null\nexit 0\n";

/// What kind of system answered the probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Posix,
    /// Its shell couldn't run `sh`.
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

/// What a probe found. `path`: the `PATH` a login session gets;
/// `probed_at`: RFC 3339. Only a `Posix` server fills the rest in.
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
        }
    }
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
    let mut script = String::from(SCRIPT_START);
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
    script.push_str(SCRIPT_END);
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
    let values: HashMap<&str, &str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix(VALUE_MARK)?.split_once('='))
        .map(|(key, value)| (key, value.trim()))
        .collect();
    if values.is_empty() {
        return ProbeResult::bare(Platform::Unknown, probed_at);
    }
    let value = |key: &str| values.get(key).copied().unwrap_or_default().to_owned();
    let found = |key: String| {
        let value = values.get(key.as_str()).filter(|v| !v.is_empty());
        value.map(|v| (*v).to_owned())
    };
    let agents = agents
        .iter()
        .map(|&(id, bin)| AgentProbe {
            provider_id: id.to_owned(),
            binary: bin.to_owned(),
            path: found(format!("bin.{id}")),
            version: found(format!("ver.{id}")),
            signed_in: cli_auth::status_probe_for(id)
                .zip(values.get(format!("auth.{id}").as_str()))
                .and_then(|(probe, out)| cli_auth::parse_status_output(&probe, out, "")),
        })
        .collect();
    ProbeResult {
        platform: Platform::Posix,
        os: value("os"),
        arch: value("arch"),
        shell: value("shell"),
        home: value("home"),
        path: value("path"),
        agents,
        probed_at,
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
    read_output(&out, dest, &agents)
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
    read_output(&out, dest, &agents)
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

fn status_args(probe: &StatusProbe) -> &'static [&'static str] {
    match *probe {
        StatusProbe::JsonBool { args, .. } | StatusProbe::Text { args, .. } => args,
    }
}

/// Letters, digits, `.`, `_` and `-` only, and not empty: nothing a shell
/// reads as syntax, even unquoted.
fn plain_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A plain word that starts with a letter or digit, so `command -v` can't
/// take it for an option.
fn plain_name(word: &str) -> bool {
    plain_word(word) && word.as_bytes()[0].is_ascii_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::list_cli_agents;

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

    /// Runs the probe script with `sh -s` here, as a server would, with
    /// `home` as HOME and `shell` as the login shell. In a session of its
    /// own, as sshd starts a command: an interactive shell with a terminal
    /// to take would stop for it.
    #[cfg(unix)]
    async fn probe_here(
        home: &std::path::Path,
        shell: &std::path::Path,
        agents: &[(&str, &str)],
    ) -> ProbeResult {
        use std::process::Stdio;
        use tokio::io::AsyncWriteExt;
        let mut sh = fleetify_core::process::tokio_command("sh");
        sh.arg("-s")
            .env("HOME", home)
            .env("SHELL", shell)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            sh.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = sh.spawn().expect("sh runs");
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(probe_script(agents).as_bytes())
            .await
            .unwrap();
        drop(stdin);
        let out =
            tokio::time::timeout(std::time::Duration::from_secs(20), child.wait_with_output())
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
        let p = probe_here(home.path(), "/bin/sh".as_ref(), &agents).await;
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
        let has_timeout = fleetify_core::process::command("sh")
            .args(["-c", "command -v timeout"])
            .output()
            .is_ok_and(|out| out.status.success());
        if !has_timeout {
            // macOS: no `timeout`, so nothing bounds it.
            return;
        }
        let home = tempfile::tempdir().unwrap();
        // Ignores the polite TERM, as an interactive shell does.
        let shell = write_script(
            home.path(),
            "hanging-shell",
            "#!/bin/sh\ntrap '' TERM\nwhile :; do sleep 1; done\n",
        );
        let started = std::time::Instant::now();
        let p = probe_here(home.path(), &shell, &[]).await;
        assert_eq!(p.platform, Platform::Posix, "{p:?}");
        assert_eq!(p.path, std::env::var("PATH").unwrap());
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }
}
