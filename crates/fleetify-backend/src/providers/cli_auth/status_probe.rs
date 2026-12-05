//! The agent's own `auth status` command, where one exists.

use super::*;

/// How an agent's own CLI reports its sign-in state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusProbe {
    /// Prints JSON whose boolean `field` is the answer
    /// (`claude auth status --json` → `loggedIn`).
    JsonBool {
        args: &'static [&'static str],
        field: &'static str,
    },
    /// Prints a sentence. `signed_out` is checked first: it usually
    /// contains `signed_in` ("Not logged in" ⊃ "logged in").
    Text {
        args: &'static [&'static str],
        signed_in: &'static str,
        signed_out: &'static str,
    },
    /// Answers with its exit code (`openclaw models status --check`: 0 ok,
    /// 2 expiring soon, 1 missing or expired). Other codes don't answer.
    ExitCode {
        args: &'static [&'static str],
        signed_in: &'static [i32],
        signed_out: &'static [i32],
    },
    /// Prints JSON whose `field` lists what the agent can use: a non-empty
    /// array ⇒ signed in (`omp models --json` → `models`).
    JsonItems {
        args: &'static [&'static str],
        field: &'static str,
    },
}

/// The agent's own, read-only sign-in check, where it has one. Its answer
/// wins over the indicators, which are kept for builds without it.
pub fn status_probe_for(id: &str) -> Option<StatusProbe> {
    match id {
        // Exit 0/1, ~0.2 s, honours CLAUDE_CONFIG_DIR and counts
        // ANTHROPIC_API_KEY / CLAUDE_CODE_OAUTH_TOKEN / Bedrock / Vertex.
        "claude-code" => Some(StatusProbe::JsonBool {
            args: &["auth", "status", "--json"],
            field: "loggedIn",
        }),
        // "Logged in using ChatGPT" / "Not logged in"; honours CODEX_HOME.
        "codex-cli" => Some(StatusProbe::Text {
            args: &["login", "status"],
            signed_in: "Logged in",
            signed_out: "Not logged in",
        }),
        // "Logged in with Builder ID" / "Not logged in" (exit 1). With
        // KIRO_API_KEY it says "Authenticated with API key", which the
        // indicator answers instead.
        "kiro-cli" => Some(StatusProbe::Text {
            args: &["whoami"],
            signed_in: "Logged in",
            signed_out: "Not logged in",
        }),
        // The models it has credentials for; none ⇒ nothing to run with.
        "oh-my-pi" => Some(StatusProbe::JsonItems {
            args: &["models", "--json"],
            field: "models",
        }),
        "openclaw" => Some(StatusProbe::ExitCode {
            args: &["models", "status", "--check"],
            signed_in: &[0, 2],
            signed_out: &[1],
        }),
        _ => None,
    }
}

pub(super) const STATUS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Read a status probe's output and exit code. `None` when it doesn't
/// answer the question (an older CLI without the command prints usage or an
/// error instead).
pub fn parse_status_output(
    probe: &StatusProbe,
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
) -> Option<bool> {
    match *probe {
        StatusProbe::ExitCode {
            signed_in,
            signed_out,
            ..
        } => {
            let code = exit_code?;
            if signed_in.contains(&code) {
                Some(true)
            } else if signed_out.contains(&code) {
                Some(false)
            } else {
                None
            }
        }
        StatusProbe::JsonItems { field, .. } => {
            let start = stdout.find('{')?;
            let v: Value = serde_json::from_str(stdout[start..].trim()).ok()?;
            Some(v.get(field)?.as_array()?.iter().next().is_some())
        }
        StatusProbe::JsonBool { field, .. } => {
            let start = stdout.find('{')?;
            let v: Value = serde_json::from_str(stdout[start..].trim()).ok()?;
            v.get(field)?.as_bool()
        }
        StatusProbe::Text {
            signed_in,
            signed_out,
            ..
        } => {
            let text = format!("{stdout}\n{stderr}");
            if text.contains(signed_out) {
                Some(false)
            } else if text.contains(signed_in) {
                Some(true)
            } else {
                None
            }
        }
    }
}

/// Run the agent's status command with the account's env. `None` when it
/// can't run, times out, or gives no answer.
pub(super) async fn run_status_probe(
    bin: &str,
    probe: &StatusProbe,
    ctx: &AuthCtx,
) -> Option<bool> {
    let args = match probe {
        StatusProbe::JsonBool { args, .. }
        | StatusProbe::Text { args, .. }
        | StatusProbe::ExitCode { args, .. }
        | StatusProbe::JsonItems { args, .. } => *args,
    };
    let mut cmd = tokio_command(bin);
    cmd.args(args)
        .envs(&ctx.env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(STATUS_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    parse_status_output(
        probe,
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
        out.status.code(),
    )
}
