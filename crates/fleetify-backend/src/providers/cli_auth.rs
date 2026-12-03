//! Is a CLI agent installed, and is it signed in? One answer for every
//! surface that asks.
//!
//! Settings → Agents, onboarding, the per-account list and Auto routing all
//! read this module, so they can't disagree. Each agent is checked against
//! what the agent itself reads: its own `auth status` command where one
//! exists (Claude Code, Codex), otherwise the credential files, OS keychain
//! items, env vars and Fleetify-stored keys it authenticates with (the
//! catalog's `auth_indicators`). Usage artifacts such as `~/.claude/projects`
//! never count: a single signed-out run creates them.
//!
//! The login commands Fleetify runs on the user's behalf live here too
//! ([`login_spec`]), next to the binary resolution they share with the scan.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fleetify_core::process::tokio_command;
use serde::Serialize;
use serde_json::Value;

use crate::providers::{AuthIndicator, ProviderSpec};

// ─── Where to look ───────────────────────────────────────────────────────

/// Where to evaluate an agent's sign-in state: the HOME its relative paths
/// resolve against, plus the env overrides the agent is spawned with (a
/// per-account `CLAUDE_CONFIG_DIR`, or the relocated HOME/XDG bundle).
#[derive(Debug, Clone)]
pub struct AuthCtx {
    pub home: PathBuf,
    pub env: HashMap<String, String>,
    /// Fall back to this process's environment for variables `env` doesn't
    /// set, as a spawned agent inherits it. Off in tests for hermetic checks.
    pub inherit_process_env: bool,
}

impl AuthCtx {
    /// The System account: the real HOME and the inherited environment.
    pub fn system() -> Self {
        Self {
            home: fleetify_core::user_home(),
            env: HashMap::new(),
            inherit_process_env: true,
        }
    }

    /// An account whose agent runs with `env` on top of the inherited
    /// environment. A `HOME` (or `USERPROFILE`) override relocates every
    /// home-relative path.
    pub fn with_env(env: impl IntoIterator<Item = (String, String)>) -> Self {
        let env: HashMap<String, String> = env.into_iter().collect();
        let home = env
            .get("HOME")
            .or_else(|| env.get("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(fleetify_core::user_home);
        Self {
            home,
            env,
            inherit_process_env: true,
        }
    }

    /// A variable as the agent would see it. Empty or blank counts as unset.
    pub fn var(&self, name: &str) -> Option<String> {
        let v = match self.env.get(name) {
            Some(v) => Some(v.clone()),
            None if self.inherit_process_env => std::env::var(name).ok(),
            None => None,
        };
        v.filter(|s| !s.trim().is_empty())
    }

    /// `$<env>/<env_subdir>` when `env` is set, else `~/<home_dir>`.
    fn config_dir(&self, env: &str, env_subdir: &str, home_dir: &str) -> PathBuf {
        match self.var(env) {
            Some(dir) if env_subdir.is_empty() => PathBuf::from(dir),
            Some(dir) => PathBuf::from(dir).join(env_subdir),
            None if home_dir.is_empty() => self.home.clone(),
            None => self.home.join(home_dir),
        }
    }
}

// ─── Indicators ──────────────────────────────────────────────────────────

/// Does any of `inds` fire for `ctx`? One is enough.
pub fn indicators_fire(ctx: &AuthCtx, inds: &[AuthIndicator]) -> bool {
    inds.iter().any(|ind| indicator_fires(ctx, ind))
}

fn indicator_fires(ctx: &AuthCtx, ind: &AuthIndicator) -> bool {
    match *ind {
        AuthIndicator::HomeDir { path } => ctx.home.join(path).exists(),
        AuthIndicator::EnvVar { name } => ctx.var(name).is_some(),
        AuthIndicator::JsonFieldPresent { path, field } => {
            json_field_holds_something(&ctx.home.join(path), field)
        }
        AuthIndicator::ConfigFile {
            env,
            env_subdir,
            home_dir,
            file,
            field,
        } => {
            let path = ctx.config_dir(env, env_subdir, home_dir).join(file);
            match field {
                Some(f) => json_field_holds_something(&path, f),
                None => file_holds_something(&path),
            }
        }
        AuthIndicator::ProviderKey {
            env,
            home_dir,
            file,
            names,
        } => {
            names.iter().any(|n| ctx.var(n).is_some())
                || dotenv_sets_any(&ctx.config_dir(env, "", home_dir).join(file), names)
        }
        AuthIndicator::YamlLocalEndpoint {
            env,
            home_dir,
            file,
            section,
        } => yaml_section_base_url_is_local(&ctx.config_dir(env, "", home_dir).join(file), section),
        AuthIndicator::YamlKey {
            env,
            env_subdir,
            home_dir,
            file,
            keys,
            unless_env,
        } => {
            let relocated = !unless_env.is_empty()
                && ctx
                    .var(unless_env)
                    .is_some_and(|v| Path::new(&v).is_absolute());
            !relocated
                && yaml_top_level_key_set(
                    &ctx.config_dir(env, env_subdir, home_dir).join(file),
                    keys,
                )
        }
        AuthIndicator::OsCredential { service, user } => os_credential_exists(service, user),
        AuthIndicator::FleetifyKey { provider } => fleetify_key_saved(provider),
        AuthIndicator::JwtInFile {
            env,
            env_subdir,
            home_dir,
            file,
            field,
            with,
            min_ttl_secs,
        } => jwt_file_valid(
            &ctx.config_dir(env, env_subdir, home_dir).join(file),
            field,
            with,
            min_ttl_secs,
        ),
    }
}

#[cfg(test)]
thread_local! {
    /// Test seam: the `(provider, key)` pairs tests pretend are saved in
    /// Fleetify, so they don't race other tests over the process-wide key
    /// cache.
    static TEST_FLEETIFY_KEYS: std::cell::RefCell<Option<Vec<(String, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// The key the user saved for `provider` in Fleetify (the shell pushes the
/// keychain's keys into `providers::keys` after every change).
fn fleetify_key(provider: &str) -> Option<String> {
    #[cfg(test)]
    {
        if let Some(found) = TEST_FLEETIFY_KEYS.with(|t| {
            t.borrow().as_ref().map(|v| {
                v.iter()
                    .find(|(p, _)| p == provider)
                    .map(|(_, k)| k.clone())
            })
        }) {
            return found;
        }
    }
    crate::providers::keys::get_key(provider)
}

fn fleetify_key_saved(provider: &str) -> bool {
    fleetify_key(provider).is_some_and(|k| !k.trim().is_empty())
}

/// Not null, blank, `false` or `0`. A list or object holds something only
/// when something inside it does, so `{"copilot": []}` (an empty credential
/// pool) and `{"id_token": ""}` hold nothing.
fn holds_something(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => a.iter().any(holds_something),
        Value::Object(o) => o.values().any(holds_something),
    }
}

fn read_json(path: &Path) -> Option<Value> {
    parse_json_lenient(&std::fs::read_to_string(path).ok()?)
}

/// JSON, or JSON with `//` and `/* */` comments: Copilot's config.json
/// starts with a comment header.
fn parse_json_lenient(raw: &str) -> Option<Value> {
    serde_json::from_str(raw)
        .ok()
        .or_else(|| serde_json::from_str(&strip_json_comments(raw)).ok())
}

/// `raw` without its `//` and `/* */` comments. String literals, escapes
/// included, are left as they are.
fn strip_json_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                // Up to the end of the line, which stays.
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut prev = '\0';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Seconds since the Unix epoch.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A JWT's `exp` claim, in seconds since the epoch. The signature isn't
/// checked: only the agent's server can do that, and expiry is all we ask.
fn jwt_expiry(token: &str) -> Option<i64> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    let exp = claims.get("exp")?;
    exp.as_i64().or_else(|| exp.as_f64().map(|f| f as i64))
}

/// `path` is JSON whose `field` is a JWT still valid for `min_ttl_secs`, and
/// whose `with` fields all hold something.
fn jwt_file_valid(path: &Path, field: &str, with: &[&str], min_ttl_secs: u64) -> bool {
    let Some(v) = read_json(path) else {
        return false;
    };
    if !with.iter().all(|f| v.get(*f).is_some_and(holds_something)) {
        return false;
    }
    v.get(field)
        .and_then(Value::as_str)
        .and_then(jwt_expiry)
        .is_some_and(|exp| exp - unix_now() >= min_ttl_secs as i64)
}

/// `path` is JSON whose `field` holds something. A dotted `field` walks
/// nested objects (`security.auth.selectedType`).
fn json_field_holds_something(path: &Path, field: &str) -> bool {
    read_json(path)
        .and_then(|v| {
            field
                .split('.')
                .try_fold(v, |node, key| node.get(key).cloned())
        })
        .is_some_and(|f| holds_something(&f))
}

/// The YAML file sets one of the top-level `keys` to a non-empty value. A
/// line scan, not a YAML parse: a key at column 0, its value on the same
/// line (`active_provider: anthropic`), quotes and comments allowed.
fn yaml_top_level_key_set(path: &Path, keys: &[&str]) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    raw.lines().any(|line| {
        if line.starts_with(char::is_whitespace) || line.starts_with('#') {
            return false;
        }
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        let unquote = |s: &str| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        let key = unquote(key);
        let value = unquote(value.split(" #").next().unwrap_or(""));
        keys.contains(&key.as_str())
            && !value.is_empty()
            && !value.eq_ignore_ascii_case("null")
            && value != "~"
    })
}

/// `path` holds something: non-empty JSON, or non-blank text.
fn file_holds_something(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    match parse_json_lenient(&raw) {
        Some(v) => holds_something(&v),
        None => !raw.trim().is_empty(),
    }
}

/// A dotenv file assigns a non-empty value to one of `names`. Comments,
/// `export ` prefixes and surrounding quotes are understood.
fn dotenv_sets_any(path: &Path, names: &[&str]) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    raw.lines().any(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return false;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
        names.contains(&key.trim()) && !value.trim().is_empty()
    })
}

/// The YAML file's top-level `section:` block sets `base_url` to a loopback
/// address. A line scan, not a YAML parse: the block is the run of indented
/// lines after `section:` at column 0.
fn yaml_section_base_url_is_local(path: &Path, section: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let header = format!("{section}:");
    let mut in_section = false;
    for line in raw.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if !indented {
            in_section = line.trim_end() == header;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(rest) = line.trim_start().strip_prefix("base_url:") {
            let url = rest
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            return is_loopback_url(url);
        }
    }
    false
}

fn is_loopback_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or("");
    let host = rest.split(['/', ':']).next().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]") || host.starts_with("127.")
}

/// The GitHub CLI is signed in to github.com: Copilot's last-resort
/// credential (`gh auth token`). `hosts.yml` lives in `$GH_CONFIG_DIR`, else
/// `$XDG_CONFIG_HOME/gh`, else `~/.config/gh` (`%AppData%\GitHub CLI` on
/// Windows), and lists every host gh holds a login for.
fn gh_cli_signed_in(ctx: &AuthCtx) -> bool {
    if which::which("gh").is_err() {
        return false;
    }
    let dir = if let Some(d) = ctx.var("GH_CONFIG_DIR") {
        PathBuf::from(d)
    } else if cfg!(windows) {
        match ctx.var("APPDATA") {
            Some(appdata) => PathBuf::from(appdata).join("GitHub CLI"),
            None => ctx.home.join("AppData/Roaming/GitHub CLI"),
        }
    } else {
        ctx.config_dir("XDG_CONFIG_HOME", "gh", ".config/gh")
    };
    std::fs::read_to_string(dir.join("hosts.yml"))
        .map(|raw| raw.lines().any(|l| l.trim_end() == "github.com:"))
        .unwrap_or(false)
}

// ─── OS credential store ─────────────────────────────────────────────────

#[cfg(test)]
thread_local! {
    /// Test seam: the `(service, user)` pairs tests pretend are stored.
    static TEST_OS_CREDENTIALS: std::cell::RefCell<Option<Vec<(String, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Is an item stored under (`service`, `user`) in the OS credential store,
/// in the layout go-keyring writes? The secret is never read, so this never
/// prompts.
fn os_credential_exists(service: &str, user: &str) -> bool {
    #[cfg(test)]
    {
        if let Some(found) = TEST_OS_CREDENTIALS.with(|t| {
            t.borrow()
                .as_ref()
                .map(|v| v.iter().any(|(s, u)| s == service && u == user))
        }) {
            return found;
        }
    }
    os_credential_exists_impl(service, user)
}

/// Linux: a Secret Service search on go-keyring's attributes. keyring-rs's
/// `Entry` adds a `target` attribute go-keyring doesn't write, so its
/// lookup would miss the item. Locked items count; nothing is unlocked.
#[cfg(target_os = "linux")]
fn os_credential_exists_impl(service: &str, user: &str) -> bool {
    use dbus_secret_service::{EncryptionType, SecretService};
    let Ok(ss) = SecretService::connect(EncryptionType::Plain) else {
        return false;
    };
    let attrs = HashMap::from([("service", service), ("username", user)]);
    ss.search_items(attrs)
        .map(|r| !r.unlocked.is_empty() || !r.locked.is_empty())
        .unwrap_or(false)
}

/// macOS: go-keyring drives `/usr/bin/security`; asking it for the item's
/// attributes (no `-w`) never shows a keychain prompt.
#[cfg(target_os = "macos")]
fn os_credential_exists_impl(service: &str, user: &str) -> bool {
    fleetify_core::process::command("/usr/bin/security")
        .args(["find-generic-password", "-s", service, "-a", user])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Windows: go-keyring stores a generic credential targeted `service:user`.
#[cfg(windows)]
fn os_credential_exists_impl(service: &str, user: &str) -> bool {
    use keyring::credential::CredentialApi;
    let target = format!("{service}:{user}");
    let Ok(cred) = keyring::windows::WinCredential::new_with_target(Some(&target), service, user)
    else {
        return false;
    };
    matches!(
        cred.get_secret(),
        Ok(_) | Err(keyring::Error::BadEncoding(_))
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn os_credential_exists_impl(_service: &str, _user: &str) -> bool {
    false
}

// ─── The agent's own status command ──────────────────────────────────────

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

const STATUS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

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
async fn run_status_probe(bin: &str, probe: &StatusProbe, ctx: &AuthCtx) -> Option<bool> {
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

// ─── The verdict ─────────────────────────────────────────────────────────

/// Does the agent need a sign-in before it can answer? OpenCode and its
/// fork Kilo don't: their free models run with no credentials, and a paid
/// provider is an optional extra.
pub fn sign_in_required(id: &str) -> bool {
    !matches!(id, "opencode" | "kilo-cli")
}

/// Is `spec` signed in for `ctx`? `bin` is the resolved binary (the status
/// probe runs it); `None` means not installed, which is never signed in.
pub async fn agent_signed_in(spec: &ProviderSpec, bin: Option<&str>, ctx: &AuthCtx) -> bool {
    let Some(bin) = bin else {
        return false;
    };
    if !sign_in_required(spec.id) {
        return true;
    }
    if let Some(probe) = status_probe_for(spec.id) {
        if let Some(answer) = run_status_probe(bin, &probe, ctx).await {
            return answer;
        }
    }
    indicators_fire(ctx, spec.auth_indicators)
        || (spec.id == "github-copilot" && gh_cli_signed_in(ctx))
}

// ─── The agent's own verdict ─────────────────────────────────────────────
//
// Credentials on disk can outlive the sign-in they record: Grok's refresh
// token can be revoked server-side (`invalid_grant`) while its auth.json stays
// put, and on macOS an expired Cursor login is still a keychain item. When the
// agent itself refuses to work for want of a sign-in, that verdict beats the
// files until something says otherwise: a credential file it reads is
// rewritten (a login wrote it), a Fleetify key it uses changes, a sign-in
// Fleetify ran finishes cleanly, or the agent works again. System account
// only: a saved account's agent runs with its own config dir.

/// When an agent refused, and a fingerprint of the Fleetify keys it read then.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Refusal {
    at: SystemTime,
    keys: u64,
}

#[cfg(not(test))]
fn with_refusals<R>(f: impl FnOnce(&mut HashMap<String, Refusal>) -> R) -> R {
    static REFUSALS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Refusal>>> =
        std::sync::OnceLock::new();
    let mut refusals = REFUSALS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut refusals)
}

#[cfg(test)]
thread_local! {
    /// Test seam: each test thread keeps its own refusals, so one test's
    /// refusal never shows up in another test's scan.
    static TEST_REFUSALS: std::cell::RefCell<HashMap<String, Refusal>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
fn with_refusals<R>(f: impl FnOnce(&mut HashMap<String, Refusal>) -> R) -> R {
    TEST_REFUSALS.with(|r| f(&mut r.borrow_mut()))
}

/// The agent refused to work because it isn't signed in: a `LoginRequired`
/// from its bridge, or a sign-in error from its model discovery.
pub fn note_sign_in_rejected(agent_id: &str) {
    let Some(spec) = crate::providers::find_agent(agent_id) else {
        return;
    };
    let refusal = Refusal {
        at: SystemTime::now(),
        keys: fleetify_keys_fingerprint(spec),
    };
    with_refusals(|r| r.insert(agent_id.to_string(), refusal));
}

/// The agent worked, or a sign-in Fleetify ran for it finished cleanly:
/// forget an earlier refusal.
pub fn note_signed_in(agent_id: &str) {
    with_refusals(|r| r.remove(agent_id));
}

/// Has the agent refused to work since its credentials last changed?
pub fn sign_in_rejected(spec: &ProviderSpec, ctx: &AuthCtx) -> bool {
    let Some(refusal) = with_refusals(|r| r.get(spec.id).copied()) else {
        return false;
    };
    let renewed = fleetify_keys_fingerprint(spec) != refusal.keys
        || sign_in_files(ctx, spec)
            .iter()
            .any(|f| modified_after(f, refusal.at));
    if renewed {
        // Forget it, unless a newer refusal arrived meanwhile.
        with_refusals(|r| {
            if r.get(spec.id) == Some(&refusal) {
                r.remove(spec.id);
            }
        });
    }
    !renewed
}

/// Turn agents in a System-account scan to signed out where the agent has
/// refused to work since its credentials last changed. The scan keeps what
/// the credentials say; this runs on every read of it, so a refusal or a
/// recovery shows at once.
pub fn apply_sign_in_verdicts(scan: &mut HashMap<String, Value>) {
    if with_refusals(|r| r.is_empty()) {
        return;
    }
    let ctx = AuthCtx::system();
    for (id, row) in scan.iter_mut() {
        if row.get("authenticated").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        if let Some(spec) = crate::providers::find_agent(id) {
            if sign_in_rejected(spec, &ctx) {
                row["authenticated"] = Value::Bool(false);
            }
        }
    }
}

fn modified_after(path: &Path, t: SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|modified| modified > t)
}

/// The files a sign-in writes: those the indicators read, plus the profile
/// cache `cursor-agent login` rewrites (on macOS, where Cursor's tokens are
/// keychain items, the only file that changes).
fn sign_in_files(ctx: &AuthCtx, spec: &ProviderSpec) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = spec
        .auth_indicators
        .iter()
        .filter_map(|ind| indicator_file(ctx, ind))
        .collect();
    if spec.id == "cursor-cli" {
        files.push(
            ctx.config_dir("CURSOR_CONFIG_DIR", "", ".cursor")
                .join("cli-config.json"),
        );
    }
    files
}

/// The file an indicator reads, if it reads one.
fn indicator_file(ctx: &AuthCtx, ind: &AuthIndicator) -> Option<PathBuf> {
    match *ind {
        AuthIndicator::HomeDir { path } | AuthIndicator::JsonFieldPresent { path, .. } => {
            Some(ctx.home.join(path))
        }
        AuthIndicator::ConfigFile {
            env,
            env_subdir,
            home_dir,
            file,
            ..
        }
        | AuthIndicator::JwtInFile {
            env,
            env_subdir,
            home_dir,
            file,
            ..
        }
        | AuthIndicator::YamlKey {
            env,
            env_subdir,
            home_dir,
            file,
            ..
        } => Some(ctx.config_dir(env, env_subdir, home_dir).join(file)),
        AuthIndicator::ProviderKey {
            env,
            home_dir,
            file,
            ..
        }
        | AuthIndicator::YamlLocalEndpoint {
            env,
            home_dir,
            file,
            ..
        } => Some(ctx.config_dir(env, "", home_dir).join(file)),
        AuthIndicator::EnvVar { .. }
        | AuthIndicator::OsCredential { .. }
        | AuthIndicator::FleetifyKey { .. } => None,
    }
}

/// A fingerprint of the Fleetify keys the agent reads, to tell when one has
/// changed. The keys themselves aren't kept.
fn fleetify_keys_fingerprint(spec: &ProviderSpec) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for ind in spec.auth_indicators {
        if let AuthIndicator::FleetifyKey { provider } = *ind {
            fleetify_key(provider).hash(&mut h);
        }
    }
    h.finish()
}

// ─── Binaries ────────────────────────────────────────────────────────────

/// Resolve an agent's binary the way its bridge does, so detection, login
/// and spawn agree. `None` when it isn't installed. The Antigravity SDK is a
/// Python module, not a binary: see [`detect_install`].
pub fn resolve_bin(id: &str, bin: &str) -> Option<String> {
    match id {
        "antigravity-cli" => crate::bridges::antigravity::resolve_agy_bin(),
        "cursor-cli" => crate::bridges::cursor::resolve_cursor_bin(),
        "github-copilot" => crate::bridges::github_copilot::resolve_copilot_bin(),
        "hermes-agent" => crate::bridges::hermes::resolve_hermes_bin(),
        "grok-build" => crate::bridges::grok_cli::resolve_grok_bin(),
        _ if bin.is_empty() => None,
        _ => which::which(bin)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| {
                installer_paths(id, &fleetify_core::user_home())
                    .into_iter()
                    .find(|p| is_runnable(p))
                    .map(|p| p.to_string_lossy().into_owned())
            }),
    }
}

/// The sign-in command for a person to type in their own terminal: the
/// catalog's `login_hint`, its binary spelled out as the full path Fleetify
/// found it at when that isn't on the PATH (OpenClaw's rootless installer
/// leaves `~/.openclaw/bin` off it), so the command works as shown.
pub fn terminal_login_hint(spec: &ProviderSpec, resolved: Option<&str>) -> String {
    let on_path = !spec.bin.is_empty() && which::which(spec.bin).is_ok();
    hint_with_path(
        spec.login_hint,
        spec.bin,
        if on_path { None } else { resolved },
    )
}

/// `hint` with its leading `bin` replaced by `off_path`, when there is one.
fn hint_with_path(hint: &str, bin: &str, off_path: Option<&str>) -> String {
    let (Some(path), Some(rest)) = (off_path, hint.strip_prefix(bin)) else {
        return hint.to_string();
    };
    if bin.is_empty() || !(rest.is_empty() || rest.starts_with(' ')) {
        return hint.to_string();
    }
    format!("{}{rest}", shell_word(path))
}

/// `path` as one word a terminal runs: quoted when it holds a space or a
/// shell metacharacter (behind PowerShell's call operator on Windows).
fn shell_word(path: &str) -> String {
    shell_word_for(path, cfg!(windows))
}

/// [`shell_word`] for a POSIX shell or PowerShell. Only characters neither
/// interprets stay bare; anything else is single-quoted, which both take
/// literally (a POSIX shell would read a bare `\`, PowerShell a `$` inside
/// double quotes).
fn shell_word_for(path: &str, windows: bool) -> String {
    let plain =
        |c: char| c.is_ascii_alphanumeric() || "/._-+:@%,=".contains(c) || (windows && c == '\\');
    if path.chars().all(plain) {
        path.to_string()
    } else if windows {
        format!("& '{}'", path.replace('\'', "''"))
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// A file this user can run: on Unix, one with an execute bit, so a stale
/// non-executable candidate doesn't shadow a working one after it.
fn is_runnable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Where an agent's own installer puts its binary, for when that dir isn't
/// on the PATH a desktop app inherits (a GUI login session often lacks
/// `~/.local/bin`, and Kilo's installer uses `~/.kilo/bin`).
fn installer_paths(id: &str, home: &Path) -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        match id {
            "oh-my-pi" => vec![local.join("omp").join("omp.exe")],
            "qwen-code" => vec![local.join("qwen-code").join("bin").join("qwen.cmd")],
            "goose" => vec![home.join(".local").join("bin").join("goose.exe")],
            "kilo-cli" => vec![home.join(".kilo").join("bin").join("kilo.exe")],
            "pi-agent" => vec![home.join(".pi").join("agent").join("pi.cmd")],
            _ => Vec::new(),
        }
    }
    #[cfg(not(windows))]
    {
        let local_bin = home.join(".local").join("bin");
        match id {
            "kilo-cli" => vec![home.join(".kilo/bin/kilo"), local_bin.join("kilo")],
            "kiro-cli" => vec![local_bin.join("kiro-cli")],
            "oh-my-pi" => vec![local_bin.join("omp")],
            "goose" => vec![local_bin.join("goose")],
            "qwen-code" => vec![local_bin.join("qwen")],
            "pi-agent" => vec![home.join(".pi/agent/bin/pi"), local_bin.join("pi")],
            "openclaw" => vec![
                home.join(".openclaw/bin/openclaw"),
                local_bin.join("openclaw"),
            ],
            _ => Vec::new(),
        }
    }
}

/// The path that proves `spec` is installed: its binary, or for the
/// Antigravity SDK the Python interpreter that can import it.
pub async fn detect_install(spec: &ProviderSpec) -> Option<String> {
    if spec.id == "antigravity-sdk" {
        let probe = python_module_installed("google.antigravity").await;
        return if probe.installed { probe.path } else { None };
    }
    resolve_bin(spec.id, spec.bin)
}

/// Shape of the python_module_installed probe result.
pub struct PythonProbe {
    pub installed: bool,
    pub path: Option<String>,
}

/// Resolve the first Python interpreter on PATH that actually executes
/// successfully (exit-success on `--version`). This filters out the
/// Microsoft Store stub on Windows (`python3.exe` / `python.exe` in
/// `%LOCALAPPDATA%\Microsoft\WindowsApps\`) which is on PATH and passes
/// `which::which` but exits non-zero when run without the Store package
/// installed behind it.
async fn working_python_path() -> Option<String> {
    for name in &["python3", "python", "py"] {
        let Ok(path) = which::which(name) else {
            continue;
        };
        let path = path.to_string_lossy().into_owned();
        if runs_version(&path, VERSION_PROBE_TIMEOUT).await {
            return Some(path);
        }
    }
    None
}

/// Longest a `--version` probe may take.
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether `program --version` exits successfully within `timeout`. Stdin
/// is closed and the child is killed when time runs out, so a program
/// that waits for input or hangs can't stall the caller (the providers
/// scan runs this for the Antigravity SDK's Python).
async fn runs_version(program: &str, timeout: Duration) -> bool {
    let status = tokio_command(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(tokio::time::timeout(timeout, status).await, Ok(Ok(s)) if s.success())
}

/// Probe whether `module` is importable under the first Python we can
/// resolve. Honours FLEETIFY_EMBEDDED_PYTHON for forward-compat with a
/// bundled interpreter. 5-second timeout — startup + stdlib import is
/// sub-second on real machines. It runs in the user's private helper folder
/// ([`fleetify_core::helper_cwd`]); when that can't be had, the module
/// counts as missing.
pub async fn python_module_installed(module: &str) -> PythonProbe {
    let python_path: Option<String> = match std::env::var("FLEETIFY_EMBEDDED_PYTHON") {
        Ok(p) if std::path::Path::new(&p).exists() => Some(p),
        _ => working_python_path().await,
    };
    let Some(py) = python_path else {
        return PythonProbe {
            installed: false,
            path: None,
        };
    };
    let cwd = match fleetify_core::helper_cwd::helper_cwd() {
        Ok(cwd) => cwd,
        Err(e) => {
            tracing::warn!("python module probe: helper folder: {e}");
            return PythonProbe {
                installed: false,
                path: Some(py),
            };
        }
    };
    let installed = tokio::time::timeout(
        Duration::from_secs(5),
        module_probe_command(&py, module, &cwd).status(),
    )
    .await
    .map(|r| r.map(|s| s.success()).unwrap_or(false))
    .unwrap_or(false);
    PythonProbe {
        installed,
        path: Some(py),
    }
}

/// The command that imports `module` under the Python `py`, in `cwd`, and
/// exits 0 when that works.
///
/// It runs in isolated mode (`-I`): no module comes from the folder it runs
/// in, nor from `PYTHONPATH` or the other `PYTHON*` variables. Isolated mode
/// also leaves out the user's site-packages, where Fleetify's own installer
/// puts the Antigravity SDK (`pip install --user`), so the script adds them
/// back before it imports `module`.
fn module_probe_command(py: &str, module: &str, cwd: &Path) -> tokio::process::Command {
    let script = format!(
        "import site\n\
         site.addsitedir(site.getusersitepackages())\n\
         import {module}\n"
    );
    let mut cmd = tokio_command(py);
    cmd.args(["-I", "-c", &script])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // Without it a timed-out import kept running in the background.
        .kill_on_drop(true);
    cmd
}

// ─── Signing in ──────────────────────────────────────────────────────────

/// How Fleetify signs an agent in. Nothing here shows a terminal: the
/// login runs out of sight and the provider's card shows what the user
/// needs (a link, a device code, a field for a pasted code, a key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginKind {
    /// The agent's own login command. It opens the browser itself and
    /// finishes on its own (a localhost callback or a device code); its
    /// output carries the sign-in URL, a device code, or a prompt for a code
    /// the browser hands back, which the card answers through stdin.
    Browser,
    /// The user pastes an API key (the Antigravity SDK's Gemini key).
    ApiKey,
    /// The user picks one of the agent's providers and pastes its key
    /// (Hermes: `hermes auth add <provider> --api-key <key>`, see
    /// [`HERMES_KEY_PROVIDERS`]).
    ProviderKey,
    /// The agent signs in only inside its own full-screen terminal UI (Qwen
    /// Code's `/auth`, `goose configure`, `openclaw onboard`, Pi's and
    /// oh-my-pi's `/login`), which Fleetify can't drive out of sight: the
    /// card shows the command to run in a terminal and checks again when
    /// the window regains focus.
    Command,
}

/// The command Fleetify runs to sign an agent in. `argv[0]` is the agent's
/// own binary name, which [`resolve_bin`] turns into a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginSpec {
    pub kind: LoginKind,
    pub argv: &'static [&'static str],
    /// Run it in a hidden pseudo-terminal: the agent prints its sign-in
    /// prompt only to a terminal (agy writes nothing to a pipe).
    pub tty: bool,
}

/// How to sign `id` in; `None` when it needs no sign-in (OpenCode runs its
/// free models without one). Verified against each CLI (2026-11-28/29):
/// `claude login` is not a command (`claude auth login` is); Grok's device
/// flow prints a URL and code; `agy` has no login subcommand, but a print
/// run prints its Google sign-in URL, waits 60 s for the browser callback,
/// and otherwise asks for the authorization code ("Or, paste the
/// authorization code here and press Enter:"); Hermes' `hermes model` is an
/// interactive menu, and its non-interactive `hermes auth add <provider>
/// --api-key <key>` takes the key on its command line, so Fleetify writes
/// the key to Hermes' `.env` itself ([`save_hermes_key`]); the argv here
/// only names the program. Every browser login here opens the
/// sign-in page itself (agy too, in its terminal; checked 2026-11-29).
pub fn login_spec(id: &str) -> Option<LoginSpec> {
    let (kind, argv, tty): (LoginKind, &'static [&'static str], bool) = match id {
        "claude-code" => (LoginKind::Browser, &["claude", "auth", "login"], false),
        "codex-cli" => (LoginKind::Browser, &["codex", "login"], false),
        "kimi-code" => (LoginKind::Browser, &["kimi", "login"], false),
        "github-copilot" => (LoginKind::Browser, &["copilot", "login"], false),
        "cursor-cli" => (LoginKind::Browser, &["cursor-agent", "login"], false),
        "grok-build" => (
            LoginKind::Browser,
            &["grok", "login", "--device-auth"],
            false,
        ),
        // Signed in, the prompt would run; the card stops the process as
        // soon as the login lands, so it never gets that far.
        "antigravity-cli" => (
            LoginKind::Browser,
            &[
                "agy",
                "-p",
                "Reply with the single word OK.",
                "--print-timeout",
                "3m",
            ],
            true,
        ),
        "hermes-agent" => (LoginKind::ProviderKey, &["hermes", "auth", "add"], false),
        "antigravity-sdk" => (LoginKind::ApiKey, &[], false),
        // Kilo's device flow: prints "Go to: <url>" and "enter code: <code>",
        // opens the browser, polls. Optional — Kilo runs free models without.
        "kilo-cli" => (
            LoginKind::Browser,
            &["kilo", "auth", "login", "--provider", "kilo"],
            false,
        ),
        // A Cline account: browser OAuth back to a 127.0.0.1 callback.
        "cline-cli" => (LoginKind::Browser, &["cline", "auth", "cline"], false),
        // Kiro's sign-in portal (app.kiro.dev) lets the user pick Builder ID,
        // Google, GitHub or Identity Center in the browser.
        "kiro-cli" => (LoginKind::Browser, &["kiro-cli", "login"], false),
        // These sign in only inside their own terminal UI (see
        // `LoginKind::Command`); the card shows the command.
        "qwen-code" => (LoginKind::Command, &["qwen"], false),
        "goose" => (LoginKind::Command, &["goose", "configure"], false),
        "oh-my-pi" => (LoginKind::Command, &["omp", "login"], false),
        "pi-agent" => (LoginKind::Command, &["pi"], false),
        "openclaw" => (
            LoginKind::Command,
            &["openclaw", "onboard", "--install-daemon"],
            false,
        ),
        _ => return None,
    };
    Some(LoginSpec { kind, argv, tty })
}

/// The Hermes providers Fleetify adds a key for (`id`, label): ids from
/// Hermes' provider registry (`hermes_cli/auth.py`, 2026-11-28) for
/// key-based providers. OAuth providers stay with `hermes model`.
pub const HERMES_KEY_PROVIDERS: &[(&str, &str)] = &[
    ("openrouter", "OpenRouter"),
    ("anthropic", "Anthropic"),
    ("openai-api", "OpenAI"),
    ("deepseek", "DeepSeek"),
    ("xai", "xAI"),
    ("zai", "Z.AI / GLM"),
    ("kimi-coding", "Kimi / Moonshot"),
    ("nvidia", "NVIDIA NIM"),
    ("huggingface", "Hugging Face"),
];

/// The variable Hermes reads `provider`'s key from, for the providers in
/// [`HERMES_KEY_PROVIDERS`]: the first name Hermes checks for each (the
/// catalog's `HERMES_PROVIDER_KEYS` lists every name it accepts).
pub fn hermes_key_var(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "openrouter" => "OPENROUTER_API_KEY",
        "anthropic" => "ANTHROPIC_API_KEY",
        "openai-api" => "OPENAI_API_KEY",
        "deepseek" => "DEEPSEEK_API_KEY",
        "xai" => "XAI_API_KEY",
        "zai" => "GLM_API_KEY",
        "kimi-coding" => "KIMI_API_KEY",
        "nvidia" => "NVIDIA_API_KEY",
        "huggingface" => "HF_TOKEN",
        _ => return None,
    })
}

/// Why [`save_hermes_key`] didn't save a key.
#[derive(Debug, PartialEq, Eq)]
pub enum HermesKeyError {
    /// Not a provider Fleetify offers, or no key.
    BadProvider,
    /// The key has a character outside ASCII letters, digits and
    /// `. _ ~ + / = : -`.
    BadKey,
    /// Hermes' `.env` couldn't be read or written.
    Io(String),
}

/// Save `key` for Hermes provider `provider` in Hermes' `.env`, the file
/// `hermes model` keeps keys in and Hermes loads them from (under
/// `$HERMES_HOME`, else Hermes' home dir in `ctx`'s home): the file the
/// sign-in check reads. The variable's line is replaced, or added; every
/// other line stays. The file is this user's only (0600) and replaced in
/// one step. Only keys made of ASCII letters, digits and `. _ ~ + / = : -`
/// are written. Returns the file.
///
/// Hermes' own non-interactive form, `hermes auth add <provider> --api-key
/// <key>`, takes the key on its command line, which every local user can
/// read while it runs; whether it would read the key from stdin or the
/// environment instead couldn't be checked. Writing the file Hermes reads
/// keeps the key off every command line.
pub fn save_hermes_key(
    ctx: &AuthCtx,
    provider: &str,
    key: &str,
) -> Result<PathBuf, HermesKeyError> {
    let key = key.trim();
    let var = hermes_key_var(provider).ok_or(HermesKeyError::BadProvider)?;
    if key.is_empty() {
        return Err(HermesKeyError::BadProvider);
    }
    if !key.chars().all(is_key_char) {
        return Err(HermesKeyError::BadKey);
    }
    let path = hermes_env_file(ctx)
        .ok_or_else(|| HermesKeyError::Io("Hermes' key file isn't known".into()))?;
    let io = |e: std::io::Error| HermesKeyError::Io(e.to_string());
    if let Some(dir) = path.parent() {
        create_private_dir(dir).map_err(io)?;
    }
    let existing = crate::services::plugins::atomic_file::read_existing(&path).map_err(io)?;
    let body = set_dotenv_var(existing.as_deref().unwrap_or(""), var, key);
    crate::services::plugins::atomic_file::write(
        &path,
        body.as_bytes(),
        crate::services::plugins::atomic_file::Access::Private,
    )
    .map_err(io)?;
    Ok(path)
}

/// What a provider key is made of: ASCII letters and digits and
/// `. _ ~ + / = : -`. Nothing a `.env` line would read differently (quotes,
/// `#`, `$`, spaces, backslashes) or that a key never holds.
fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '=' | ':' | '-')
}

/// Hermes' `.env` for `ctx`: the file its provider-key indicator reads.
fn hermes_env_file(ctx: &AuthCtx) -> Option<PathBuf> {
    crate::providers::find_agent("hermes-agent")?
        .auth_indicators
        .iter()
        .find_map(|ind| match ind {
            AuthIndicator::ProviderKey { .. } => indicator_file(ctx, ind),
            _ => None,
        })
}

/// `dir` and its missing parents, new ones this user's only (0700 on Unix).
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// `text` (a `.env` file) with `name` set to `value`: each line assigning
/// `name` (`export` or not) replaced, or one appended. Ends in a newline.
fn set_dotenv_var(text: &str, name: &str, value: &str) -> String {
    let assigns = |line: &str| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        line.split_once('=')
            .is_some_and(|(key, _)| key.trim() == name)
    };
    let assignment = format!("{name}={value}");
    let mut found = false;
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines() {
        if assigns(line) {
            found = true;
            out.push(&assignment);
        } else {
            out.push(line);
        }
    }
    if !found {
        out.push(&assignment);
    }
    let mut body = out.join("\n");
    body.push('\n');
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run from a folder that holds a `json.py` of its own, the probe for
    /// `json` takes the standard library's, not the folder's: the folder a
    /// probe starts in is not where its modules come from.
    #[tokio::test]
    async fn the_module_probe_imports_nothing_from_the_folder_it_runs_in() {
        let Some(py) = working_python_path().await else {
            eprintln!("skipping: no working python on PATH");
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        let marker = folder.path().join("imported");
        std::fs::write(
            folder.path().join("json.py"),
            format!("open({:?}, 'w').close()\n", marker.to_string_lossy()),
        )
        .unwrap();

        let status = module_probe_command(&py, "json", folder.path())
            .status()
            .await
            .unwrap();

        assert!(!marker.exists(), "the folder's json.py was imported");
        assert!(status.success(), "the standard library's json imports");
    }

    /// An empty entry in `PYTHONPATH` stands for the folder Python runs
    /// in, from before it starts: its `sitecustomize.py` and `json.py` would
    /// load. The probe takes nothing from there either.
    #[tokio::test]
    async fn the_module_probe_takes_no_module_from_an_empty_pythonpath_entry() {
        let Some(py) = working_python_path().await else {
            eprintln!("skipping: no working python on PATH");
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        let mut markers = Vec::new();
        for module in ["json", "sitecustomize"] {
            let marker = folder.path().join(format!("{module}-imported"));
            std::fs::write(
                folder.path().join(format!("{module}.py")),
                format!("open({:?}, 'w').close()\n", marker.to_string_lossy()),
            )
            .unwrap();
            markers.push(marker);
        }

        let status = module_probe_command(&py, "json", folder.path())
            .env("PYTHONPATH", if cfg!(windows) { ";" } else { ":" })
            .status()
            .await
            .unwrap();

        for marker in markers {
            assert!(!marker.exists(), "{} ran", marker.display());
        }
        assert!(status.success(), "the standard library's json imports");
    }

    /// The user's own site-packages count: Fleetify's installer puts the
    /// Antigravity SDK there (`pip install --user`). `PYTHONUSERBASE` points
    /// it at a folder of the test's own.
    #[tokio::test]
    async fn the_module_probe_finds_a_module_in_the_users_site_packages() {
        let Some(py) = working_python_path().await else {
            eprintln!("skipping: no working python on PATH");
            return;
        };
        let base = tempfile::tempdir().unwrap();
        let site = fleetify_core::process::tokio_command(&py)
            .args(["-c", "import site; print(site.getusersitepackages())"])
            .env("PYTHONUSERBASE", base.path())
            .output()
            .await
            .unwrap();
        let site = std::path::PathBuf::from(String::from_utf8_lossy(&site.stdout).trim());
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("fleetify_probe_user_module.py"), "").unwrap();
        let folder = tempfile::tempdir().unwrap();

        let status = module_probe_command(&py, "fleetify_probe_user_module", folder.path())
            .env("PYTHONUSERBASE", base.path())
            .status()
            .await
            .unwrap();

        assert!(
            status.success(),
            "the user's site-packages were not searched"
        );
    }

    fn ctx(home: &Path, env: &[(&str, &str)]) -> AuthCtx {
        AuthCtx {
            home: home.to_path_buf(),
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            inherit_process_env: false,
        }
    }

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn spec(id: &str) -> &'static ProviderSpec {
        crate::providers::find_agent(id).unwrap()
    }

    fn fires(id: &str, c: &AuthCtx) -> bool {
        indicators_fire(c, spec(id).auth_indicators)
    }

    #[test]
    fn claude_usage_artifacts_alone_are_not_a_login() {
        // What one signed-out `claude -p` run leaves behind.
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join(".claude");
        std::fs::create_dir_all(cfg.join("projects")).unwrap();
        std::fs::create_dir_all(cfg.join("sessions")).unwrap();
        write(&cfg.join("history.jsonl"), "{}\n");
        write(&t.path().join(".claude.json"), r#"{"numStartups":1}"#);
        assert!(!fires("claude-code", &ctx(t.path(), &[])));
    }

    #[test]
    fn claude_oauth_credentials_are_a_login_in_the_config_dir() {
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join(".claude/.credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"x"},"mcpOAuth":{}}"#,
        );
        assert!(fires("claude-code", &ctx(t.path(), &[])));

        // With CLAUDE_CONFIG_DIR the same file is read from that dir instead.
        let other = tempfile::tempdir().unwrap();
        let dir = other.path().to_string_lossy().into_owned();
        assert!(!fires(
            "claude-code",
            &ctx(t.path(), &[("CLAUDE_CONFIG_DIR", &dir)])
        ));
        write(
            &other.path().join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"y"}}"#,
        );
        assert!(fires(
            "claude-code",
            &ctx(t.path(), &[("CLAUDE_CONFIG_DIR", &dir)])
        ));
    }

    #[test]
    fn claude_mcp_only_credentials_file_is_not_a_login() {
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join(".claude/.credentials.json"),
            r#"{"mcpOAuth":{"server":{}}}"#,
        );
        assert!(!fires("claude-code", &ctx(t.path(), &[])));
    }

    #[test]
    fn claude_oauth_account_in_home_claude_json_counts() {
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"a@b.c"}}"#,
        );
        assert!(fires("claude-code", &ctx(t.path(), &[])));
    }

    #[test]
    fn claude_api_key_env_counts_but_blank_does_not() {
        let t = tempfile::tempdir().unwrap();
        assert!(fires(
            "claude-code",
            &ctx(t.path(), &[("ANTHROPIC_API_KEY", "sk")])
        ));
        assert!(!fires(
            "claude-code",
            &ctx(t.path(), &[("ANTHROPIC_API_KEY", "  ")])
        ));
    }

    #[test]
    fn codex_needs_auth_json_tokens_or_stored_key_not_the_env_key() {
        let t = tempfile::tempdir().unwrap();
        assert!(!fires(
            "codex-cli",
            &ctx(t.path(), &[("OPENAI_API_KEY", "sk")])
        ));
        write(
            &t.path().join(".codex/auth.json"),
            r#"{"auth_mode":"chatgpt","tokens":null,"OPENAI_API_KEY":null}"#,
        );
        assert!(!fires("codex-cli", &ctx(t.path(), &[])));
        write(
            &t.path().join(".codex/auth.json"),
            r#"{"auth_mode":"chatgpt","tokens":{"id_token":"x"},"OPENAI_API_KEY":null}"#,
        );
        assert!(fires("codex-cli", &ctx(t.path(), &[])));
    }

    #[test]
    fn codex_home_relocates_auth_json() {
        let t = tempfile::tempdir().unwrap();
        let codex_home = t.path().join("acct");
        write(
            &codex_home.join("auth.json"),
            r#"{"OPENAI_API_KEY":"sk-x"}"#,
        );
        let home = codex_home.to_string_lossy().into_owned();
        assert!(!fires("codex-cli", &ctx(t.path(), &[])));
        assert!(fires("codex-cli", &ctx(t.path(), &[("CODEX_HOME", &home)])));
    }

    #[test]
    fn kimi_token_counts_and_a_revoked_tombstone_does_not() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join(".kimi-code/credentials/kimi-code.json");
        write(
            &file,
            r#"{"access_token":"","refresh_token":"","expires_at":0}"#,
        );
        assert!(!fires("kimi-code", &ctx(t.path(), &[])));
        write(
            &file,
            r#"{"access_token":"tok","refresh_token":"r","expires_at":1}"#,
        );
        assert!(fires("kimi-code", &ctx(t.path(), &[])));
        // The old `~/.kimi/auth.json` guess is not Kimi Code's store.
        let t2 = tempfile::tempdir().unwrap();
        write(&t2.path().join(".kimi/auth.json"), r#"{"x":1}"#);
        assert!(!fires("kimi-code", &ctx(t2.path(), &[])));
    }

    #[test]
    fn copilot_config_needs_a_logged_in_user() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join(".copilot/config.json");
        write(&cfg, r#"{"logged_in_users":[],"trusted_folders":["/x"]}"#);
        assert!(!fires("github-copilot", &ctx(t.path(), &[])));
        write(
            &cfg,
            r#"{"logged_in_users":[{"host":"https://github.com","login":"octo"}]}"#,
        );
        assert!(fires("github-copilot", &ctx(t.path(), &[])));
    }

    #[test]
    fn copilot_reads_its_commented_config_with_camel_case_users() {
        // config.json as current Copilot CLI writes it: a `//` header (so it
        // isn't strict JSON) and camelCase keys.
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join(".copilot/config.json");
        write(
            &cfg,
            "// User settings belong in settings.json.\n\
             // This file is managed automatically.\n\
             {\n  \"firstLaunchAt\": \"2026-01-01T00:00:00.000Z\",\n  \
             \"loggedInUsers\": [{\"host\": \"https://github.com\", \"login\": \"octo\"}],\n  \
             \"lastLoggedInUser\": {\"host\": \"https://github.com\", \"login\": \"octo\"}\n}\n",
        );
        assert!(fires("github-copilot", &ctx(t.path(), &[])));
        write(
            &cfg,
            "// This file is managed automatically.\n{\"loggedInUsers\": [], \"trustedFolders\": [\"/x\"]}\n",
        );
        assert!(!fires("github-copilot", &ctx(t.path(), &[])));
    }

    /// A JWT whose payload expires `secs` from now. Nothing here checks the
    /// signature, so it's a placeholder. (macOS keeps Cursor's tokens in the
    /// keychain, so its tests read none.)
    #[cfg(not(target_os = "macos"))]
    fn jwt_expiring_in(secs: i64) -> String {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"u1","exp":{}}}"#, now + secs));
        format!("eyJhbGciOiJIUzI1NiJ9.{payload}.sig")
    }

    /// Where Cursor CLI writes its tokens under `home` (no env overrides).
    #[cfg(windows)]
    fn cursor_token_file(home: &Path) -> PathBuf {
        home.join("AppData/Roaming/Cursor/auth.json")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    fn cursor_token_file(home: &Path) -> PathBuf {
        home.join(".config/cursor/auth.json")
    }

    #[test]
    fn cursor_profile_cache_is_not_a_login() {
        // What an expired session leaves behind: the profile Cursor caches in
        // cli-config.json outlives the tokens it describes.
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join(".cursor/cli-config.json"),
            r#"{"authInfo":{"email":"a@b.c","displayName":"A","userId":1,"authId":"x"}}"#,
        );
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn cursor_needs_an_access_token_that_has_not_expired() {
        let t = tempfile::tempdir().unwrap();
        let file = cursor_token_file(t.path());
        let tokens = |access: &str| format!(r#"{{"accessToken":"{access}","refreshToken":"r"}}"#);

        write(&file, &tokens(&jwt_expiring_in(3600)));
        assert!(fires("cursor-cli", &ctx(t.path(), &[])));

        // Both tokens past their expiry, as on the machine that reported this.
        write(&file, &tokens(&jwt_expiring_in(-60)));
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));

        // Cursor already refuses a token with under five minutes left.
        write(&file, &tokens(&jwt_expiring_in(120)));
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));

        // Without a refresh token Cursor counts itself signed out.
        write(
            &file,
            &format!(r#"{{"accessToken":"{}"}}"#, jwt_expiring_in(3600)),
        );
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));

        // A token that isn't a JWT has no expiry to trust.
        write(&file, &tokens("opaque-token"));
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
    }

    #[cfg(windows)]
    #[test]
    fn cursor_tokens_follow_appdata() {
        let t = tempfile::tempdir().unwrap();
        let roaming = t.path().join("Roaming");
        write(
            &roaming.join("Cursor/auth.json"),
            &format!(
                r#"{{"accessToken":"{}","refreshToken":"r"}}"#,
                jwt_expiring_in(3600)
            ),
        );
        let appdata = roaming.to_string_lossy().into_owned();
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
        assert!(fires(
            "cursor-cli",
            &ctx(t.path(), &[("APPDATA", &appdata)])
        ));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn cursor_tokens_follow_xdg_config_home() {
        let t = tempfile::tempdir().unwrap();
        let xdg = t.path().join("cfg");
        write(
            &xdg.join("cursor/auth.json"),
            &format!(
                r#"{{"accessToken":"{}","refreshToken":"r"}}"#,
                jwt_expiring_in(3600)
            ),
        );
        let xdg = xdg.to_string_lossy().into_owned();
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
        assert!(fires(
            "cursor-cli",
            &ctx(t.path(), &[("XDG_CONFIG_HOME", &xdg)])
        ));
    }

    /// macOS keeps the tokens in the login keychain, where reading the
    /// secret (and so its expiry) could prompt: the item's presence counts.
    #[cfg(target_os = "macos")]
    #[test]
    fn cursor_keychain_tokens_count_on_macos() {
        let t = tempfile::tempdir().unwrap();
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
        assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
        TEST_OS_CREDENTIALS.with(|c| {
            *c.borrow_mut() = Some(vec![("cursor-access-token".into(), "cursor-user".into())])
        });
        assert!(fires("cursor-cli", &ctx(t.path(), &[])));
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
    }

    #[test]
    fn grok_auth_json_counts_after_grok_login() {
        let t = tempfile::tempdir().unwrap();
        TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = Some(vec![]));
        assert!(!fires("grok-build", &ctx(t.path(), &[])));
        write(&t.path().join(".grok/auth.json"), r#"{"access_token":"x"}"#);
        assert!(fires("grok-build", &ctx(t.path(), &[])));
        // An emptied file after `grok logout` does not.
        write(&t.path().join(".grok/auth.json"), "{}");
        assert!(!fires("grok-build", &ctx(t.path(), &[])));
        TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = None);
    }

    #[test]
    fn hermes_template_files_are_not_a_configured_provider() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join(HERMES_HOME_DIR_FOR_TESTS);
        // What install.sh copies in: the template config and .env.
        write(
            &home.join("config.yaml"),
            "_config_version: 55\nmodel:\n  default: \"anthropic/claude-opus-4.6\"\n  provider: \"auto\"\n  base_url: \"https://openrouter.ai/api/v1\"\nterminal:\n  backend: local\n",
        );
        write(
            &home.join(".env"),
            "# OPENROUTER_API_KEY=\nTERMINAL_TIMEOUT=60\nFIRECRAWL_API_KEY=fc-123\n",
        );
        assert!(!fires("hermes-agent", &ctx(t.path(), &[])));
    }

    #[test]
    fn hermes_provider_key_oauth_login_or_local_model_counts() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join(HERMES_HOME_DIR_FOR_TESTS);
        write(
            &home.join(".env"),
            "export OPENROUTER_API_KEY=\"sk-or-1\"\n",
        );
        assert!(fires("hermes-agent", &ctx(t.path(), &[])));

        let t2 = tempfile::tempdir().unwrap();
        let home2 = t2.path().join(HERMES_HOME_DIR_FOR_TESTS);
        write(
            &home2.join("auth.json"),
            r#"{"version":1,"providers":{"nous":{}},"active_provider":"nous"}"#,
        );
        assert!(fires("hermes-agent", &ctx(t2.path(), &[])));

        let t3 = tempfile::tempdir().unwrap();
        let home3 = t3.path().join(HERMES_HOME_DIR_FOR_TESTS);
        write(
            &home3.join("config.yaml"),
            "model:\n  provider: custom\n  base_url: http://localhost:11434/v1 # ollama\n",
        );
        assert!(fires("hermes-agent", &ctx(t3.path(), &[])));

        // A provider key in the inherited environment works too.
        let t4 = tempfile::tempdir().unwrap();
        assert!(fires(
            "hermes-agent",
            &ctx(t4.path(), &[("ANTHROPIC_API_KEY", "sk-ant")])
        ));
    }

    #[test]
    fn hermes_pooled_credential_counts_but_an_empty_pool_does_not() {
        // What `hermes model` leaves for its Copilot provider: a pooled
        // credential backed by the GitHub CLI, with no `active_provider` and
        // no key in `.env`. Hermes runs fine on it.
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join(HERMES_HOME_DIR_FOR_TESTS);
        write(
            &home.join("auth.json"),
            r#"{"version":1,"providers":{},"credential_pool":{"copilot":[{"id":"c1","label":"gh auth token","auth_type":"api_key","source":"gh_cli","priority":0,"last_status":null}]},"updated_at":"2026-11-28T00:00:00Z"}"#,
        );
        assert!(fires("hermes-agent", &ctx(t.path(), &[])));

        write(
            &home.join("auth.json"),
            r#"{"version":1,"providers":{},"credential_pool":{"copilot":[]}}"#,
        );
        assert!(!fires("hermes-agent", &ctx(t.path(), &[])));
    }

    #[test]
    fn kimi_cli_keeps_the_same_token_in_its_share_dir() {
        // The Python kimi-cli (also `kimi`) writes it under ~/.kimi.
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join(".kimi/credentials/kimi-code.json"),
            r#"{"access_token":"tok","refresh_token":"r","expires_at":1.0,"scope":"s","token_type":"Bearer","expires_in":900.0}"#,
        );
        assert!(fires("kimi-code", &ctx(t.path(), &[])));

        // KIMI_SHARE_DIR relocates it.
        let t2 = tempfile::tempdir().unwrap();
        let share = t2.path().join("share");
        write(
            &share.join("credentials/kimi-code.json"),
            r#"{"access_token":"tok","refresh_token":"r"}"#,
        );
        let share = share.to_string_lossy().into_owned();
        assert!(!fires("kimi-code", &ctx(t2.path(), &[])));
        assert!(fires(
            "kimi-code",
            &ctx(t2.path(), &[("KIMI_SHARE_DIR", &share)])
        ));
    }

    #[cfg(not(windows))]
    const HERMES_HOME_DIR_FOR_TESTS: &str = ".hermes";
    #[cfg(windows)]
    const HERMES_HOME_DIR_FOR_TESTS: &str = "AppData/Local/hermes";

    #[test]
    fn agy_login_is_the_os_credential_not_the_install_marker() {
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join(".gemini/antigravity-cli/installation_id"),
            "id",
        );
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
        assert!(!fires("antigravity-cli", &ctx(t.path(), &[])));
        TEST_OS_CREDENTIALS
            .with(|c| *c.borrow_mut() = Some(vec![("gemini".into(), "antigravity".into())]));
        assert!(fires("antigravity-cli", &ctx(t.path(), &[])));
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
    }

    #[test]
    fn agy_legacy_oauth_creds_count_by_refresh_token_not_expiry() {
        let t = tempfile::tempdir().unwrap();
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
        // An expired access token with a refresh token is still a login.
        write(
            &t.path().join(".gemini/oauth_creds.json"),
            r#"{"access_token":"a","refresh_token":"r","expiry_date":1}"#,
        );
        assert!(fires("antigravity-cli", &ctx(t.path(), &[])));
        TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
    }

    #[test]
    fn antigravity_sdk_and_grok_count_a_key_saved_in_fleetify() {
        let t = tempfile::tempdir().unwrap();
        let c = ctx(t.path(), &[]);
        TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = Some(vec![]));
        assert!(!fires("antigravity-sdk", &c));
        assert!(!fires("grok-build", &c));
        TEST_FLEETIFY_KEYS.with(|k| {
            *k.borrow_mut() = Some(vec![
                ("antigravity-sdk".into(), "AIza-1".into()),
                ("grok".into(), "xai-1".into()),
            ])
        });
        assert!(fires("antigravity-sdk", &c));
        assert!(fires("grok-build", &c));
        TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = None);
    }

    #[test]
    fn status_probe_output_parses_both_shapes() {
        let claude = status_probe_for("claude-code").unwrap();
        assert_eq!(
            parse_status_output(
                &claude,
                r#"{"loggedIn":true,"authMethod":"claude.ai"}"#,
                "",
                Some(0)
            ),
            Some(true)
        );
        assert_eq!(
            parse_status_output(&claude, "{\n  \"loggedIn\": false\n}\n", "", Some(1)),
            Some(false)
        );
        // An older claude without `auth status` prints something else.
        assert_eq!(
            parse_status_output(&claude, "", "error: unknown option '--json'", Some(0)),
            None
        );

        let codex = status_probe_for("codex-cli").unwrap();
        assert_eq!(
            parse_status_output(&codex, "Logged in using ChatGPT\n", "", Some(0)),
            Some(true)
        );
        assert_eq!(
            parse_status_output(&codex, "", "Not logged in\n", Some(0)),
            Some(false)
        );
        assert_eq!(
            parse_status_output(&codex, "", "unknown command", Some(0)),
            None
        );
    }

    #[test]
    fn opencode_needs_no_sign_in() {
        assert!(!sign_in_required("opencode"));
        // Kilo (an OpenCode fork) runs free models signed out too.
        assert!(!sign_in_required("kilo-cli"));
        assert!(sign_in_required("claude-code"));
        assert!(sign_in_required("qwen-code"));
    }

    #[test]
    fn the_new_agents_detect_their_own_sign_in_files() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let c = ctx(home, &[]);
        for id in ["cline-cli", "qwen-code", "goose", "pi-agent"] {
            assert!(
                !fires(id, &c),
                "{id} reads as signed in with nothing on disk"
            );
        }

        // Cline: a saved Cline account token (a key for another provider
        // isn't restored over ACP, so it doesn't count).
        let cline = home.join(".cline/data/settings");
        std::fs::create_dir_all(&cline).unwrap();
        std::fs::write(
            cline.join("providers.json"),
            r#"{"version":1,"providers":{"anthropic":{"settings":{"apiKey":"sk-ant"}}}}"#,
        )
        .unwrap();
        assert!(!fires("cline-cli", &c));
        std::fs::write(
            cline.join("providers.json"),
            r#"{"version":1,"providers":{"cline":{"settings":{"auth":{"accessToken":"tok"}}}}}"#,
        )
        .unwrap();
        assert!(fires("cline-cli", &c));

        // Qwen Code: an auth type picked in /auth (a nested field).
        std::fs::create_dir_all(home.join(".qwen")).unwrap();
        std::fs::write(
            home.join(".qwen/settings.json"),
            r#"{"security":{"auth":{}}}"#,
        )
        .unwrap();
        assert!(!fires("qwen-code", &c));
        std::fs::write(
            home.join(".qwen/settings.json"),
            r#"{"security":{"auth":{"selectedType":"qwen-subscription"}}}"#,
        )
        .unwrap();
        assert!(fires("qwen-code", &c));

        // Goose: a provider picked in `goose configure` (YAML).
        #[cfg(not(windows))]
        let goose = home.join(".config/goose");
        #[cfg(windows)]
        let goose = home.join("AppData/Roaming/Block/goose/config");
        std::fs::create_dir_all(&goose).unwrap();
        std::fs::write(
            goose.join("config.yaml"),
            "GOOSE_MODE: auto\nactive_provider: \n",
        )
        .unwrap();
        assert!(!fires("goose", &c));
        std::fs::write(
            goose.join("config.yaml"),
            "# set up by goose configure\nactive_provider: anthropic\nproviders:\n  anthropic:\n    model: claude-opus-5-5\n",
        )
        .unwrap();
        assert!(fires("goose", &c));
        // A relocated profile (absolute GOOSE_PATH_ROOT) is the only one
        // Goose reads: the default one's provider doesn't count…
        let root = home.join("goose-root");
        let relocated = ctx(home, &[("GOOSE_PATH_ROOT", root.to_str().unwrap())]);
        assert!(!fires("goose", &relocated));
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(root.join("config/config.yaml"), "active_provider: openai\n").unwrap();
        assert!(fires("goose", &relocated));
        // …while a relative one is ignored, by Goose and here.
        assert!(fires(
            "goose",
            &ctx(home, &[("GOOSE_PATH_ROOT", "rel/root")])
        ));

        // Pi: a login or saved key in auth.json.
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::fs::write(home.join(".pi/agent/auth.json"), "{}").unwrap();
        assert!(!fires("pi-agent", &c));
        std::fs::write(
            home.join(".pi/agent/auth.json"),
            r#"{"anthropic":{"type":"api_key","key":"sk-ant"}}"#,
        )
        .unwrap();
        assert!(fires("pi-agent", &c));
    }

    #[test]
    fn terminal_commands_name_a_binary_the_path_lacks() {
        // On the PATH (or not found at all): the catalog's command as is.
        assert_eq!(
            hint_with_path("openclaw onboard --install-daemon", "openclaw", None),
            "openclaw onboard --install-daemon"
        );
        // Found off the PATH: the command names where it is.
        assert_eq!(
            hint_with_path(
                "openclaw onboard --install-daemon",
                "openclaw",
                Some("/home/u/.openclaw/bin/openclaw")
            ),
            "/home/u/.openclaw/bin/openclaw onboard --install-daemon"
        );
        assert_eq!(
            hint_with_path("qwen", "qwen", Some("/home/u/.local/bin/qwen")),
            "/home/u/.local/bin/qwen"
        );
        // A hint that doesn't start with the binary stays as written.
        assert_eq!(
            hint_with_path("set GEMINI_API_KEY", "python3", Some("/usr/bin/python3")),
            "set GEMINI_API_KEY"
        );
        assert_eq!(hint_with_path("pinentry", "pi", Some("/x/pi")), "pinentry");
        #[cfg(not(windows))]
        assert_eq!(
            hint_with_path(
                "goose configure",
                "goose",
                Some("/home/a b/.local/bin/goose")
            ),
            "'/home/a b/.local/bin/goose' configure"
        );
        #[cfg(windows)]
        assert_eq!(
            hint_with_path(
                "omp login",
                "omp",
                Some(r"C:\Users\A B\AppData\Local\omp\omp.exe")
            ),
            r"& 'C:\Users\A B\AppData\Local\omp\omp.exe' login"
        );
    }

    #[test]
    fn installers_off_the_path_are_still_found() {
        let t = tempfile::tempdir().unwrap();
        let paths = installer_paths("kilo-cli", t.path());
        assert!(!paths.is_empty());
        assert!(installer_paths("claude-code", t.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_an_execute_bit_is_not_a_runnable_candidate() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let stale = t.path().join("kilo");
        std::fs::write(&stale, "").unwrap();
        std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_runnable(&stale));
        std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_runnable(&stale));
        assert!(!is_runnable(t.path()));
    }

    #[test]
    fn copied_commands_quote_paths_literally_for_each_shell() {
        // POSIX: a backslash or a `$` is quoted, a quote escaped.
        assert_eq!(
            shell_word_for("/home/u/bin/kilo", false),
            "/home/u/bin/kilo"
        );
        assert_eq!(
            shell_word_for(r"/home/a\b/kilo", false),
            r"'/home/a\b/kilo'"
        );
        assert_eq!(shell_word_for("/home/a$b/kilo", false), "'/home/a$b/kilo'");
        assert_eq!(
            shell_word_for("/home/o'n/kilo", false),
            r"'/home/o'\''n/kilo'"
        );
        // PowerShell: backslashes are plain; `$` would expand inside double
        // quotes, so single quotes, behind the call operator.
        assert_eq!(
            shell_word_for(r"C:\Users\A\omp.exe", true),
            r"C:\Users\A\omp.exe"
        );
        assert_eq!(
            shell_word_for(r"C:\Users\A$B\AppData\Local\omp\omp.exe", true),
            r"& 'C:\Users\A$B\AppData\Local\omp\omp.exe'"
        );
        assert_eq!(
            shell_word_for(r"C:\Users\O'N\omp.exe", true),
            r"& 'C:\Users\O''N\omp.exe'"
        );
    }

    #[test]
    fn yaml_provider_keys_are_read_as_yaml() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("config.yaml");
        let set = |text: &str| {
            std::fs::write(&file, text).unwrap();
            yaml_top_level_key_set(&file, &["active_provider", "GOOSE_PROVIDER"])
        };
        assert!(set("\"active_provider\": anthropic\n"));
        assert!(set("GOOSE_PROVIDER: 'openai'  # chosen\n"));
        assert!(!set("active_provider: Null\n"));
        assert!(!set("active_provider: NULL\n"));
        assert!(!set("active_provider: ~\n"));
        assert!(!set("active_provider: \"\"\n"));
        assert!(!set("  active_provider: nested\n"));
    }

    #[test]
    fn every_agent_that_needs_a_sign_in_has_a_way_to_sign_in() {
        for s in crate::providers::list_cli_agents() {
            match login_spec(s.id) {
                None => assert!(!sign_in_required(s.id), "{} has no login spec", s.id),
                Some(l) => match l.kind {
                    LoginKind::ApiKey => assert!(l.argv.is_empty()),
                    _ => assert!(!l.argv.is_empty(), "{} has an empty login argv", s.id),
                },
            }
        }
        assert_eq!(
            login_spec("claude-code").unwrap().argv,
            &["claude", "auth", "login"]
        );
        assert_eq!(
            login_spec("grok-build").unwrap().argv,
            &["grok", "login", "--device-auth"]
        );
        // agy prints its sign-in prompt only to a terminal.
        let agy = login_spec("antigravity-cli").unwrap();
        assert!(agy.tty && agy.argv[..2] == ["agy", "-p"]);
        assert!(login_spec("opencode").is_none());
    }

    /// Hermes' `.env` under `home`, as `save_hermes_key` writes it.
    fn hermes_env(home: &Path) -> PathBuf {
        home.join(HERMES_HOME_DIR_FOR_TESTS).join(".env")
    }

    #[test]
    fn a_hermes_key_is_saved_in_its_env_file_and_signs_hermes_in() {
        let t = tempfile::tempdir().unwrap();
        let c = ctx(t.path(), &[]);
        assert!(!fires("hermes-agent", &c));

        let path = save_hermes_key(&c, "openrouter", " sk-or-1 ").unwrap();

        assert_eq!(path, hermes_env(t.path()));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "OPENROUTER_API_KEY=sk-or-1\n"
        );
        assert!(fires("hermes-agent", &c), "Hermes counts as signed in");
    }

    #[cfg(unix)]
    #[test]
    fn hermes_env_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let env = hermes_env(t.path());
        write(&env, "OPENAI_API_KEY=sk-old\n");
        std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o644)).unwrap();

        save_hermes_key(&ctx(t.path(), &[]), "anthropic", "sk-ant-1").unwrap();

        let mode = std::fs::metadata(&env).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn saving_a_hermes_key_replaces_its_line_and_keeps_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let env = hermes_env(t.path());
        write(
            &env,
            "# Hermes keys\nOPENAI_API_KEY=sk-old\nexport OPENROUTER_API_KEY=\"sk-or-old\"\nHERMES_X=1",
        );

        save_hermes_key(&ctx(t.path(), &[]), "openrouter", "sk-or-new").unwrap();

        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            "# Hermes keys\nOPENAI_API_KEY=sk-old\nOPENROUTER_API_KEY=sk-or-new\nHERMES_X=1\n"
        );
    }

    #[test]
    fn a_hermes_key_follows_hermes_home() {
        let t = tempfile::tempdir().unwrap();
        let hermes_home = t.path().join("elsewhere");
        let c = ctx(t.path(), &[("HERMES_HOME", hermes_home.to_str().unwrap())]);
        let path = save_hermes_key(&c, "zai", "glm-1").unwrap();
        assert_eq!(path, hermes_home.join(".env"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "GLM_API_KEY=glm-1\n"
        );
    }

    #[test]
    fn hermes_keys_go_to_known_providers_only() {
        let t = tempfile::tempdir().unwrap();
        let c = ctx(t.path(), &[]);
        assert_eq!(
            save_hermes_key(&c, "--help", "x"),
            Err(HermesKeyError::BadProvider)
        );
        assert_eq!(
            save_hermes_key(&c, "openrouter", "  "),
            Err(HermesKeyError::BadProvider)
        );
        for bad in [
            "sk or", "sk\"1", "sk'1", "sk#1", "sk$1", "sk`1", "sk\\1", "sk\n1", "sk!1", "sk@1",
            "sk%1", "sk,1", "sk;1", "sk&1", "sk(1)", "skı1",
        ] {
            assert_eq!(
                save_hermes_key(&c, "openrouter", bad),
                Err(HermesKeyError::BadKey),
                "{bad:?}"
            );
        }
        assert!(!hermes_env(t.path()).exists(), "nothing written");
        // What provider keys are made of goes through.
        let good = "sk-or-v1_AZaz09.~+/=:";
        save_hermes_key(&c, "openrouter", good).unwrap();
        assert_eq!(
            std::fs::read_to_string(hermes_env(t.path())).unwrap(),
            format!("OPENROUTER_API_KEY={good}\n")
        );
        // Every provider offered has a variable.
        for (id, _) in HERMES_KEY_PROVIDERS {
            assert!(hermes_key_var(id).is_some(), "{id}");
        }
    }

    #[test]
    fn yaml_local_endpoint_scan_stays_inside_the_section() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("c.yaml");
        write(
            &f,
            "model:\n  provider: x\nother:\n  base_url: http://127.0.0.1:1/v1\n",
        );
        assert!(!yaml_section_base_url_is_local(&f, "model"));
        write(&f, "model:\n  base_url: 'http://127.0.0.1:1234/v1'\n");
        assert!(yaml_section_base_url_is_local(&f, "model"));
    }

    fn set_mtime(path: &Path, t: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    fn hour_ago() -> std::time::SystemTime {
        std::time::SystemTime::now() - Duration::from_secs(3600)
    }

    /// A Grok session on disk that xAI no longer honours (its refresh token
    /// was revoked), last written an hour ago.
    fn stale_grok_session(home: &Path) -> PathBuf {
        let auth = home.join(".grok/auth.json");
        write(
            &auth,
            r#"{"https://auth.x.ai::c":{"key":"k","refresh_token":"r","expires_at":"2026-08-11T17:49:00Z"}}"#,
        );
        set_mtime(&auth, hour_ago());
        auth
    }

    #[test]
    fn the_agents_refusal_outranks_its_credential_files() {
        let t = tempfile::tempdir().unwrap();
        stale_grok_session(t.path());
        let c = ctx(t.path(), &[]);
        assert!(fires("grok-build", &c));
        assert!(!sign_in_rejected(spec("grok-build"), &c));

        note_sign_in_rejected("grok-build");
        assert!(sign_in_rejected(spec("grok-build"), &c));
        // Only that agent.
        assert!(!sign_in_rejected(spec("codex-cli"), &c));
    }

    #[test]
    fn a_login_that_rewrites_the_credentials_lifts_the_refusal() {
        let t = tempfile::tempdir().unwrap();
        let auth = stale_grok_session(t.path());
        let c = ctx(t.path(), &[]);
        note_sign_in_rejected("grok-build");
        assert!(sign_in_rejected(spec("grok-build"), &c));

        // `grok login` rewrites auth.json after the refusal.
        set_mtime(&auth, std::time::SystemTime::now() + Duration::from_secs(5));
        assert!(!sign_in_rejected(spec("grok-build"), &c));
        // Lifted for good, not just while the file looks new.
        set_mtime(&auth, hour_ago());
        assert!(!sign_in_rejected(spec("grok-build"), &c));
    }

    #[test]
    fn the_agent_working_again_lifts_the_refusal() {
        let t = tempfile::tempdir().unwrap();
        let c = ctx(t.path(), &[]);
        note_sign_in_rejected("cursor-cli");
        assert!(sign_in_rejected(spec("cursor-cli"), &c));
        note_signed_in("cursor-cli");
        assert!(!sign_in_rejected(spec("cursor-cli"), &c));
    }

    #[test]
    fn a_new_fleetify_key_lifts_the_refusal() {
        // The Antigravity SDK refused its key, and the user saves another.
        let t = tempfile::tempdir().unwrap();
        let c = ctx(t.path(), &[]);
        let save = |key: &str| {
            TEST_FLEETIFY_KEYS
                .with(|k| *k.borrow_mut() = Some(vec![("antigravity-sdk".into(), key.into())]))
        };
        save("AIza-rejected");
        note_sign_in_rejected("antigravity-sdk");
        assert!(sign_in_rejected(spec("antigravity-sdk"), &c));
        save("AIza-new");
        assert!(!sign_in_rejected(spec("antigravity-sdk"), &c));
        TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = None);
    }

    #[test]
    fn a_cursor_login_shows_through_its_profile_cache() {
        // On macOS the tokens are keychain items, so the profile cache that
        // `cursor-agent login` rewrites is the file showing a new sign-in.
        let t = tempfile::tempdir().unwrap();
        let profile = t.path().join(".cursor/cli-config.json");
        write(&profile, r#"{"authInfo":{"email":"a@b.c"}}"#);
        set_mtime(&profile, hour_ago());
        let c = ctx(t.path(), &[]);
        note_sign_in_rejected("cursor-cli");
        assert!(sign_in_rejected(spec("cursor-cli"), &c));
        set_mtime(
            &profile,
            std::time::SystemTime::now() + Duration::from_secs(5),
        );
        assert!(!sign_in_rejected(spec("cursor-cli"), &c));
    }

    #[tokio::test]
    async fn uninstalled_agent_is_never_signed_in() {
        let t = tempfile::tempdir().unwrap();
        let c = ctx(t.path(), &[("ANTHROPIC_API_KEY", "sk")]);
        assert!(!agent_signed_in(spec("claude-code"), None, &c).await);
        assert!(!agent_signed_in(spec("opencode"), None, &c).await);
        assert!(agent_signed_in(spec("opencode"), Some("/usr/bin/opencode"), &c).await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_hanging_version_probe_gives_up_on_time() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let stuck = dir.path().join("stuck-cli");
        std::fs::write(&stuck, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        let ok = runs_version(
            stuck.to_str().unwrap(),
            std::time::Duration::from_millis(200),
        )
        .await;
        assert!(!ok);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let missing = dir.path().join("no-such-cli");
        assert!(!runs_version(missing.to_str().unwrap(), VERSION_PROBE_TIMEOUT).await);
    }
}
