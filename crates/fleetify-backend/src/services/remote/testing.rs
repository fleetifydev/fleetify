//! A fake `ssh` for the connection tests: `sh` scripts that act like
//! OpenSSH for masters, `-O check`/`-O exit`, remote commands, failed
//! sign-ins and askpass questions, so the connection manager, the probe and
//! the router run against them instead of a server. The host part of the
//! destination picks what happens (`authfail.*`, `unreachable.*`,
//! `needpass.*`, `hostkey.*`, `slowexit.*`, `cmdfails.*`, `flaky.*`; any
//! other host is a good server). Remote commands run here, as a user whose home is
//! `home/` in the fake's directory and whose login shell finds only what
//! [`FakeSsh::install_cli`] put there, so a probe never reads this
//! machine's dotfiles or runs its CLIs. The fake
//! askpass hands its question to [`bridge_fake_askpass`] through files, so
//! prompts travel through the real [`PromptBroker`] without HTTP.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use super::prompts::PromptBroker;

/// How often [`bridge_fake_askpass`] looks for a question.
const BRIDGE_POLL: Duration = Duration::from_millis(20);

/// The fake `ssh`. Flags come first, then the destination, then an optional
/// `--` and the remote command. Every run appends its arguments, joined by
/// spaces, to `calls.log` next to it. A master is `-o ControlMaster=yes`
/// with `-N`; `-M` is refused, because with `ControlMaster=yes` it puts real
/// ssh in ask mode, where every client must be allowed through askpass. A
/// master leaves a file at its `ControlPath`, as ssh leaves its socket, and
/// keeps its state in `<ControlPath>.pid`. A master whose `ControlPath` a
/// live master already holds doesn't replace it: as OpenSSH does, it says
/// "ControlSocket … already exists, disabling multiplexing" and stays a
/// plain session. `slowexit.*` takes a second to act on `-O exit`;
/// `cmdfails.*` signs in but fails every command with exit 1, as a server
/// whose shell can't run it does; `flaky.*` is a good server until
/// [`FakeSsh::fail_flaky`] makes its sign-ins fail. With `BatchMode=yes`
/// nothing is asked: a sign-in that needs an answer fails. A remote command runs with the fake
/// server's `HOME` and `SHELL`. `ControlPath=none` means no socket, as it
/// does to ssh.
const FAKE_SSH: &str = r#"#!/bin/sh
dir=${0%/*}
printf '%s\n' "$*" >> "$dir/calls.log"

HOST_KEY_PROMPT="The authenticity of host 'staging (10.0.0.5)' can't be established.
ED25519 key fingerprint is SHA256:Ab+c/9=.
Are you sure you want to continue connecting (yes/no/[fingerprint])? "

control_path= op= master= no_command= batch=
while [ $# -gt 0 ]; do
	case $1 in
	-o)
		case ${2-} in
		ControlPath=none) control_path= ;;
		ControlPath=*) control_path=${2#ControlPath=} ;;
		ControlMaster=yes) master=1 ;;
		BatchMode=yes) batch=1 ;;
		esac
		shift 2 ;;
	-O) op=${2-}; shift 2 ;;
	-p | -i) shift 2 ;;
	-M)
		echo "fake ssh: -M with ControlMaster=yes means ask" >&2
		exit 255 ;;
	-N) no_command=1; shift ;;
	-T | -t) shift ;;
	-*) printf 'fake ssh: unexpected option %s\n' "$1" >&2; exit 255 ;;
	*) break ;;
	esac
done
dest=${1-}
if [ -z "$dest" ]; then
	echo "fake ssh: no destination" >&2
	exit 255
fi
shift
if [ "${1-}" = -- ]; then shift; fi
cmd=$*
host=${dest##*@}
state=$control_path

# Whether process $1 runs. A killed master nobody reaped yet is a zombie,
# which `kill -0` still finds: that one is dead too.
running() {
	kill -0 "$1" 2>/dev/null || return 1
	case $(ps -o stat= -p "$1" 2>/dev/null) in *Z*) return 1 ;; esac
}

# Whether a master runs for $state; its pid in $pid. A master killed with
# SIGKILL leaves its pidfile behind, so the pid must still run.
master_alive() {
	[ -n "$state" ] || return 1
	{ read -r pid < "$state.pid"; } 2>/dev/null || return 1
	running "$pid"
}

# Whether the pidfile still names this master.
owns_pidfile() {
	{ read -r owner < "$state.pid"; } 2>/dev/null && [ "$owner" = "$$" ]
}

# Signs in to the server, as ssh does before a command or a master. Exits
# as ssh does when that fails.
sign_in() {
	case $host in
	authfail.*)
		echo "ubuntu@authfail: Permission denied (publickey,password)." >&2
		exit 255 ;;
	unreachable.*)
		printf 'ssh: Could not resolve hostname %s: Name or service not known\n' "$host" >&2
		exit 255 ;;
	needpass.*)
		if [ "$(ask "ubuntu@needpass's password: ")" != hunter2 ]; then
			echo "Permission denied (password)." >&2
			exit 255
		fi ;;
	hostkey.*)
		if [ "$(ask "$HOST_KEY_PROMPT")" != yes ]; then
			echo "Host key verification failed." >&2
			exit 255
		fi ;;
	flaky.*)
		case $(cat "$dir/flaky" 2>/dev/null) in
		auth)
			echo "ubuntu@flaky: Permission denied (publickey,password)." >&2
			exit 255 ;;
		down)
			printf 'ssh: Could not resolve hostname %s: Name or service not known\n' "$host" >&2
			exit 255 ;;
		esac ;;
	esac
}

# Prints the askpass program's answer to $1. With BatchMode=yes ssh asks
# nothing, and the sign-in fails as if the answer were wrong.
ask() {
	[ -z "$batch" ] || return 1
	[ -n "${SSH_ASKPASS-}" ] || return 1
	"$SSH_ASKPASS" "$1"
}

if [ -n "$op" ]; then
	if [ -z "$state" ]; then
		echo 'No ControlPath specified for "-O" command' >&2
		exit 255
	fi
	if ! master_alive; then
		printf 'Control socket connect(%s): No such file or directory\n' "$state" >&2
		exit 255
	fi
	case $op in
	check)
		printf 'Master running (pid=%s)\n' "$pid" >&2
		exit 0 ;;
	exit)
		case $host in slowexit.*) sleep 1 ;; esac
		rm -f "$state.pid" "$state"
		kill "$pid" 2>/dev/null
		# Returns once the master is gone (at most 2 s).
		n=0
		while [ $n -lt 40 ] && running "$pid"; do
			sleep 0.05
			n=$((n + 1))
		done
		echo "Exit request sent." >&2
		exit 0 ;;
	*)
		printf 'fake ssh: unsupported -O %s\n' "$op" >&2
		exit 255 ;;
	esac
fi

if [ -n "$master" ] && [ -n "$no_command" ]; then
	if [ -z "$state" ]; then
		echo "fake ssh: a master needs a ControlPath" >&2
		exit 255
	fi
	sign_in
	if master_alive; then
		# ssh can't listen where a master listens: it carries on alone,
		# connected and without a socket, until it is stopped.
		printf 'ControlSocket %s already exists, disabling multiplexing\n' "$state" >&2
		trap 'exit 0' HUP INT TERM
		while [ -d "$dir" ]; do sleep 0.05; done
		exit 0
	fi
	trap 'if owns_pidfile; then rm -f "$state.pid" "$state"; fi; exit 0' HUP INT TERM
	echo "$$" > "$state.pid.$$" && mv -f "$state.pid.$$" "$state.pid"
	: > "$state"
	# Short sleeps: a SIGKILL leaves at most one behind, for 50 ms. A master
	# whose pidfile is gone (its test's directory too) stops by itself.
	while owns_pidfile; do sleep 0.05; done
	exit 0
fi

if [ -z "$cmd" ]; then
	echo "fake ssh: no remote command" >&2
	exit 255
fi
# A command rides a live master; without one, ssh signs in itself.
master_alive || sign_in
case $host in
cmdfails.*)
	printf "fake ssh: the server can't run %s\n" "$cmd" >&2
	exit 1 ;;
esac
HOME=$dir/home SHELL=$dir/login-shell
export HOME SHELL
exec sh -c "$cmd"
"#;

/// The fake server's login shell: runs its last argument (the command of
/// `-lic CMD`) with the `PATH` a profile would give it, `$HOME/bin` alone.
const FAKE_LOGIN_SHELL: &str = r#"#!/bin/sh
[ $# -gt 0 ] || exit 1
eval "cmd=\${$#}"
PATH=$HOME/bin
export PATH
exec /bin/sh -c "$cmd"
"#;

/// The fake askpass: writes the token (`FLEETIFY_ASKPASS_TOKEN`) and the
/// question (`argv[1]`) to `ask.req`, the token on the first line, then
/// waits for `ask.ans` (prints it, exit 0) or `ask.cancel` (exit 1). Gives
/// up after 60 s or once its directory is gone.
const FAKE_ASKPASS: &str = r#"#!/bin/sh
dir=${0%/*}
rm -f "$dir/ask.ans" "$dir/ask.cancel"
printf '%s\n%s' "${FLEETIFY_ASKPASS_TOKEN-}" "${1-}" > "$dir/ask.req.$$"
mv -f "$dir/ask.req.$$" "$dir/ask.req"
n=0
while [ -d "$dir" ] && [ $n -lt 1200 ]; do
	if [ -f "$dir/ask.ans" ]; then
		cat "$dir/ask.ans"
		echo
		rm -f "$dir/ask.req" "$dir/ask.ans"
		exit 0
	fi
	if [ -f "$dir/ask.cancel" ]; then
		rm -f "$dir/ask.req" "$dir/ask.cancel"
		exit 1
	fi
	sleep 0.05
	n=$((n + 1))
done
exit 1
"#;

/// A fake `ssh` and askpass in a temporary directory, removed on drop.
pub struct FakeSsh {
    dir: tempfile::TempDir,
    /// The fake `ssh` program.
    pub program: PathBuf,
    /// The fake askpass program, for `SSH_ASKPASS`.
    pub askpass: PathBuf,
}

impl FakeSsh {
    /// The directory holding the scripts, `calls.log` and the askpass's
    /// files.
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// The fake `ssh`'s runs so far, oldest first: each run's arguments
    /// joined by spaces.
    pub fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir().join("calls.log"))
            .map(|log| log.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The fake server's home.
    pub fn home(&self) -> PathBuf {
        self.dir().join("home")
    }

    /// From now on, signing in to a `flaky.*` server fails as `how` says:
    /// `"auth"` refused, `"down"` unreachable; `None` lets it in again.
    pub fn fail_flaky(&self, how: Option<&str>) {
        let flag = self.dir().join("flaky");
        match how {
            Some(how) => std::fs::write(flag, how).expect("the flaky flag"),
            None => {
                let _ = std::fs::remove_file(flag);
            }
        }
    }

    /// Installs `script` as program `name` on the fake server's login
    /// `PATH`; its path.
    pub fn install_cli(&self, name: &str, script: &str) -> PathBuf {
        let bin = self.home().join("bin");
        std::fs::create_dir_all(&bin).expect("the fake server's bin");
        write_script(&bin, name, script)
    }
}

/// Writes the fake `ssh` and askpass into a new temporary directory.
pub fn fake_ssh() -> FakeSsh {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let program = write_script(dir.path(), "ssh", FAKE_SSH);
    let askpass = write_script(dir.path(), "askpass", FAKE_ASKPASS);
    write_script(dir.path(), "login-shell", FAKE_LOGIN_SHELL);
    FakeSsh {
        dir,
        program,
        askpass,
    }
}

/// Writes an executable script through a `sh` child, so this process never
/// holds it open for writing. A rename wouldn't do: a child another test
/// forks meanwhile inherits the descriptor until its own exec, and running
/// the script while any process holds it open fails with ETXTBSY ("Text
/// file busy").
pub fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    let mut sh = fleetify_core::process::command("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("sh runs");
    let mut stdin = sh.stdin.take().expect("sh's stdin");
    stdin
        .write_all(body.as_bytes())
        .expect("the script is written");
    drop(stdin);
    let status = sh.wait().expect("sh finishes");
    assert!(status.success(), "writing {name} failed: {status}");
    path
}

/// The pid in the fake master's pidfile in `control_dir`, if there is one.
/// A master stopped with `-O exit` or a signal it can trap removes its
/// pidfile; one killed with SIGKILL leaves it behind.
pub fn master_pid(control_dir: &Path) -> Option<u32> {
    std::fs::read_dir(control_dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".pid"))
        .find_map(|entry| {
            std::fs::read_to_string(entry.path())
                .ok()?
                .trim()
                .parse()
                .ok()
        })
}

/// Answers the fake askpass's questions through `broker`, one at a time:
/// takes `ask.req`, asks [`PromptBroker::ask`] with its token and question,
/// and writes the answer to `ask.ans`, or creates `ask.cancel` when there is
/// none (cancelled, timed out, unknown token). Ends once the fake's
/// directory is gone.
pub fn bridge_fake_askpass(
    broker: Arc<PromptBroker>,
    fake: &FakeSsh,
) -> tokio::task::JoinHandle<()> {
    let dir = fake.dir().to_path_buf();
    tokio::spawn(async move {
        let request = dir.join("ask.req");
        while dir.exists() {
            let Ok(text) = std::fs::read_to_string(&request) else {
                tokio::time::sleep(BRIDGE_POLL).await;
                continue;
            };
            // Taken, so the next `ask.req` is a new question.
            let _ = std::fs::remove_file(&request);
            let (token, prompt) = text.split_once('\n').unwrap_or((text.as_str(), ""));
            match broker.ask(token, prompt).await {
                Ok(Some(answer)) => {
                    // Renamed into place: the askpass never reads half of it.
                    let partial = dir.join("ask.ans.partial");
                    if std::fs::write(&partial, answer).is_ok() {
                        let _ = std::fs::rename(&partial, dir.join("ask.ans"));
                    }
                }
                Ok(None) | Err(_) => {
                    let _ = std::fs::write(dir.join("ask.cancel"), "");
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::remote::prompts::{PromptKind, PromptRequest};
    use crate::services::remote::ssh_cmd::{self, AskpassEnv, SshDest};
    use crate::services::remote::state::RemoteEvent;
    use fleetify_core::process::tokio_command;
    use std::process::Output;
    use std::time::Instant;
    use tokio::io::AsyncWriteExt;
    use tokio::sync::broadcast;

    /// Longest a test waits for the fake.
    const WAIT: Duration = Duration::from_secs(10);

    /// OpenSSH's host key question, as `prompts`' classification test has it.
    const HOST_KEY_TEXT: &str = "The authenticity of host 'staging (10.0.0.5)' can't be established.\nED25519 key fingerprint is SHA256:Ab+c/9=.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";

    /// `ubuntu@<host>`, as a saved manual connection names it.
    fn dest(host: &str) -> Vec<String> {
        SshDest::Manual {
            host: host.into(),
            user: Some("ubuntu".into()),
            port: None,
            identity_file: None,
        }
        .args(Path::new("/nonexistent-home"))
    }

    /// The control socket in `ctl` of a saved server `c1` at `host`.
    fn sock(ctl: &Path, host: &str) -> PathBuf {
        ssh_cmd::control_path(ctl, "c1", &dest(host))
    }

    fn master_args(ctl: &Path, host: &str) -> Vec<String> {
        let mut args = ssh_cmd::control_options(&sock(ctl, host), true);
        args.extend(ssh_cmd::common_options());
        args.push("-N".into());
        args.extend(dest(host));
        args
    }

    fn op_args(ctl: &Path, host: &str, op: &str) -> Vec<String> {
        let mut args = ssh_cmd::control_options(&sock(ctl, host), false);
        args.extend(["-O".into(), op.into()]);
        args.extend(dest(host));
        args
    }

    /// A remote command through the control socket in `ctl`, or straight
    /// to the server without one.
    fn run_args(ctl: Option<&Path>, host: &str, cmd: &str) -> Vec<String> {
        let mut args = ctl.map_or_else(Vec::new, |ctl| {
            ssh_cmd::control_options(&sock(ctl, host), false)
        });
        args.extend(ssh_cmd::common_options());
        args.extend(dest(host));
        args.extend(["--".into(), cmd.into()]);
        args
    }

    fn command(fake: &FakeSsh, args: &[String]) -> tokio::process::Command {
        let mut command = tokio_command(&fake.program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    async fn output(fake: &FakeSsh, args: &[String]) -> Output {
        tokio::time::timeout(WAIT, command(fake, args).output())
            .await
            .expect("the fake ssh finishes")
            .expect("the fake ssh runs")
    }

    fn stdout(out: &Output) -> String {
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn stderr(out: &Output) -> String {
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    /// Runs `-O check` until it exits with `code`.
    async fn check_until(fake: &FakeSsh, ctl: &Path, host: &str, code: i32) -> Output {
        let start = Instant::now();
        loop {
            let out = output(fake, &op_args(ctl, host, "check")).await;
            if out.status.code() == Some(code) {
                return out;
            }
            assert!(
                start.elapsed() < WAIT,
                "-O check never exited {code}: {out:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn control_dir(fake: &FakeSsh) -> PathBuf {
        let ctl = fake.dir().join("ctl");
        std::fs::create_dir(&ctl).unwrap();
        ctl
    }

    #[tokio::test]
    async fn fake_ssh_runs_commands_and_masters() {
        let fake = fake_ssh();
        let ctl = control_dir(&fake);

        let out = output(&fake, &run_args(Some(&ctl), "ok.test", "echo hi")).await;
        assert_eq!((out.status.code(), stdout(&out)), (Some(0), "hi\n".into()));

        // stdin reaches the remote command.
        let mut sh = command(&fake, &run_args(Some(&ctl), "ok.test", "sh -s"));
        let mut child = sh.stdin(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"echo $((1 + 2))\n").await.unwrap();
        drop(stdin);
        let out = tokio::time::timeout(WAIT, child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!((out.status.code(), stdout(&out)), (Some(0), "3\n".into()));

        let mut master = command(&fake, &master_args(&ctl, "ok.test"))
            .spawn()
            .unwrap();
        let check = check_until(&fake, &ctl, "ok.test", 0).await;
        let pid = master.id().unwrap();
        assert!(
            stderr(&check).contains(&format!("Master running (pid={pid})")),
            "{check:?}"
        );
        assert_eq!(master_pid(&ctl), Some(pid));
        // ssh leaves its socket where `ControlPath` says.
        assert!(sock(&ctl, "ok.test").exists());

        let exit = output(&fake, &op_args(&ctl, "ok.test", "exit")).await;
        assert_eq!(exit.status.code(), Some(0), "{exit:?}");
        let check = output(&fake, &op_args(&ctl, "ok.test", "check")).await;
        assert_eq!(check.status.code(), Some(255));
        assert_eq!(
            stderr(&check).trim_end(),
            format!(
                "Control socket connect({}): No such file or directory",
                sock(&ctl, "ok.test").display()
            )
        );
        assert!(!sock(&ctl, "ok.test").exists(), "the socket stayed behind");
        tokio::time::timeout(WAIT, master.wait())
            .await
            .expect("the master exits")
            .unwrap();
        assert_eq!(master_pid(&ctl), None);

        let calls = fake.calls();
        assert!(
            calls[0].contains(" ControlMaster=no ") && calls[0].ends_with(" -- echo hi"),
            "{calls:?}"
        );
        assert_eq!(
            calls
                .iter()
                .filter(|line| line.contains("ControlMaster=yes"))
                .count(),
            1,
            "{calls:?}"
        );
    }

    #[tokio::test]
    async fn a_command_rides_a_live_master_without_signing_in_again() {
        let fake = fake_ssh();
        let ctl = control_dir(&fake);
        // Without askpass, signing in to needpass.test is denied at once.
        let no_askpass = || {
            let mut ssh = command(&fake, &run_args(Some(&ctl), "needpass.test", "echo rode"));
            ssh.env_remove("SSH_ASKPASS");
            ssh
        };
        let out = tokio::time::timeout(WAIT, no_askpass().output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(out.status.code(), Some(255), "{out:?}");
        assert_eq!(stderr(&out).trim_end(), "Permission denied (password).");

        let (tx, mut events) = broadcast::channel(16);
        let broker = Arc::new(PromptBroker::new(tx));
        let _bridge = bridge_fake_askpass(Arc::clone(&broker), &fake);
        let guard = broker.issue_token("c1", true);
        let mut ssh = command(&fake, &master_args(&ctl, "needpass.test"));
        let _master = ssh
            .envs(fake_askpass_env(&fake, &guard.token))
            .spawn()
            .unwrap();
        let prompt = tokio::time::timeout(WAIT, next_prompt(&mut events))
            .await
            .expect("the master asks");
        assert!(broker.answer(&prompt.id, Some("hunter2".into())));
        check_until(&fake, &ctl, "needpass.test", 0).await;

        let out = tokio::time::timeout(WAIT, no_askpass().output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (out.status.code(), stdout(&out)),
            (Some(0), "rode\n".into()),
            "{out:?}"
        );
        assert!(broker.pending().is_empty(), "the command asked again");
    }

    #[tokio::test]
    async fn fake_ssh_fails_like_openssh() {
        let fake = fake_ssh();
        let ctl = control_dir(&fake);
        for (host, line) in [
            (
                "authfail.test",
                "ubuntu@authfail: Permission denied (publickey,password).",
            ),
            (
                "unreachable.test",
                "ssh: Could not resolve hostname unreachable.test: Name or service not known",
            ),
        ] {
            for args in [
                master_args(&ctl, host),
                run_args(Some(&ctl), host, "echo hi"),
            ] {
                let out = output(&fake, &args).await;
                assert_eq!(out.status.code(), Some(255), "{host}: {out:?}");
                assert_eq!(stderr(&out).trim_end(), line, "{host}");
                assert_eq!(stdout(&out), "", "{host}");
            }
        }
        assert_eq!(master_pid(&ctl), None);

        // `-M` with `ControlMaster=yes` is ssh's ask mode: refused loudly.
        let mut ask_mode = master_args(&ctl, "ok.test");
        ask_mode.insert(0, "-M".into());
        let out = output(&fake, &ask_mode).await;
        assert_eq!(out.status.code(), Some(255));
        assert_eq!(
            stderr(&out).trim_end(),
            "fake ssh: -M with ControlMaster=yes means ask"
        );
        assert_eq!(master_pid(&ctl), None);
    }

    #[tokio::test]
    async fn a_second_master_on_a_live_masters_path_carries_on_without_it() {
        let fake = fake_ssh();
        let ctl = control_dir(&fake);
        let mut first = command(&fake, &master_args(&ctl, "ok.test"))
            .spawn()
            .unwrap();
        check_until(&fake, &ctl, "ok.test", 0).await;
        let pid = first.id().unwrap();

        let mut second = command(&fake, &master_args(&ctl, "ok.test"))
            .spawn()
            .unwrap();
        let mut stderr = second.stderr.take().unwrap();
        let mut line = Vec::new();
        let read = async {
            use tokio::io::AsyncReadExt;
            let mut byte = [0u8; 1];
            while stderr.read(&mut byte).await.unwrap() == 1 && byte[0] != b'\n' {
                line.push(byte[0]);
            }
        };
        tokio::time::timeout(WAIT, read)
            .await
            .expect("the second master says why");
        let line = String::from_utf8(line).unwrap();
        assert!(
            line.starts_with("ControlSocket ")
                && line.ends_with(" already exists, disabling multiplexing"),
            "{line}"
        );
        // Still a session of its own, and the first master keeps the socket.
        assert!(
            second.try_wait().unwrap().is_none(),
            "the second one exited"
        );
        assert_eq!(master_pid(&ctl), Some(pid));
        second.kill().await.unwrap();
        let check = output(&fake, &op_args(&ctl, "ok.test", "check")).await;
        assert!(stderr_has_pid(&check, pid), "{check:?}");
        first.kill().await.unwrap();
    }

    fn stderr_has_pid(out: &Output, pid: u32) -> bool {
        out.status.code() == Some(0) && stderr(out).contains(&format!("Master running (pid={pid})"))
    }

    #[tokio::test]
    async fn a_master_killed_without_warning_reads_as_dead() {
        let fake = fake_ssh();
        let ctl = control_dir(&fake);
        let mut master = command(&fake, &master_args(&ctl, "ok.test"))
            .spawn()
            .unwrap();
        check_until(&fake, &ctl, "ok.test", 0).await;

        // SIGKILL, as `kill_on_drop` sends: no trap runs.
        master.start_kill().unwrap();
        // Not reaped yet: a zombie is dead too.
        check_until(&fake, &ctl, "ok.test", 255).await;
        assert!(master_pid(&ctl).is_some(), "the pidfile stays behind");
        tokio::time::timeout(WAIT, master.wait())
            .await
            .unwrap()
            .unwrap();
        let check = output(&fake, &op_args(&ctl, "ok.test", "check")).await;
        assert_eq!(check.status.code(), Some(255));
        let exit = output(&fake, &op_args(&ctl, "ok.test", "exit")).await;
        assert_eq!(exit.status.code(), Some(255));
    }

    async fn next_prompt(events: &mut broadcast::Receiver<RemoteEvent>) -> PromptRequest {
        loop {
            if let RemoteEvent::Prompt { prompt } = events.recv().await.unwrap() {
                return prompt;
            }
        }
    }

    /// The environment that sends the fake's questions, under `token`, to
    /// [`bridge_fake_askpass`].
    fn fake_askpass_env(fake: &FakeSsh, token: &str) -> Vec<(String, String)> {
        ssh_cmd::askpass_env(
            &AskpassEnv {
                program: fake.askpass.clone(),
                url: "http://127.0.0.1:9/unused".into(),
                token: token.into(),
            },
            false,
        )
    }

    /// Runs `echo signed-in` straight on `host`, answering ssh's question
    /// with `answer` through a real broker: the question, ssh's output, and
    /// whether the token ended cancelled.
    async fn sign_in_answering(host: &str, answer: Option<&str>) -> (PromptRequest, Output, bool) {
        let fake = fake_ssh();
        let (tx, mut events) = broadcast::channel(16);
        let broker = Arc::new(PromptBroker::new(tx));
        let bridge = bridge_fake_askpass(Arc::clone(&broker), &fake);
        let guard = broker.issue_token("c1", true);
        let mut ssh = command(&fake, &run_args(None, host, "echo signed-in"));
        let child = ssh
            .envs(fake_askpass_env(&fake, &guard.token))
            .spawn()
            .unwrap();

        let prompt = tokio::time::timeout(WAIT, next_prompt(&mut events))
            .await
            .expect("ssh asks");
        assert!(broker.answer(&prompt.id, answer.map(Into::into)));
        let out = tokio::time::timeout(WAIT, child.wait_with_output())
            .await
            .expect("ssh finishes")
            .unwrap();
        bridge.abort();
        (prompt, out, guard.cancelled())
    }

    #[tokio::test]
    async fn a_password_prompt_goes_through_the_broker() {
        let (prompt, out, _) = sign_in_answering("needpass.test", Some("hunter2")).await;
        assert_eq!(prompt.kind, PromptKind::Password);
        assert_eq!(prompt.text, "ubuntu@needpass's password: ");
        assert_eq!(
            (out.status.code(), stdout(&out)),
            (Some(0), "signed-in\n".into()),
            "{out:?}"
        );

        let (_, out, cancelled) = sign_in_answering("needpass.test", Some("wrong")).await;
        assert_eq!(out.status.code(), Some(255));
        assert_eq!(stderr(&out).trim_end(), "Permission denied (password).");
        assert!(!cancelled);

        let (_, out, cancelled) = sign_in_answering("needpass.test", None).await;
        assert_eq!(out.status.code(), Some(255));
        assert_eq!(stderr(&out).trim_end(), "Permission denied (password).");
        assert!(cancelled);
    }

    #[tokio::test]
    async fn a_host_key_prompt_goes_through_the_broker() {
        let (prompt, out, _) = sign_in_answering("hostkey.test", Some("yes")).await;
        assert_eq!(prompt.text, HOST_KEY_TEXT);
        assert_eq!(
            prompt.kind,
            PromptKind::HostKey {
                fingerprint: Some("SHA256:Ab+c/9=".into())
            }
        );
        assert_eq!(
            (out.status.code(), stdout(&out)),
            (Some(0), "signed-in\n".into()),
            "{out:?}"
        );

        let (_, out, _) = sign_in_answering("hostkey.test", Some("no")).await;
        assert_eq!(out.status.code(), Some(255));
        assert_eq!(stderr(&out).trim_end(), "Host key verification failed.");
    }
}
