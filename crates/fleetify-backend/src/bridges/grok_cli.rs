//! Grok Build CLI bridge over the Agent Client Protocol (ACP).
//!
//! Drives `grok agent stdio` (xAI's Grok Build CLI, a JSON-RPC 2.0 / nd-JSON
//! ACP server over stdio). One of the hand-forked ACP bridges that share
//! `acp::forks` (like OpenCode's) — Grok's ACP surface is the common one
//! (`protocolVersion: 1`, `loadSession: true`, the same `session/update`
//! dialect), verified against a live `grok agent stdio` handshake (grok
//! `v0.2.56`). Three things set it apart:
//!
//!   * **Auth = `XAI_API_KEY` env injection, no `authenticate`.** Grok's ACP
//!     `authenticate` is non-functional; `session/new` errors `-32000
//!     "Authentication required"` unless `XAI_API_KEY` is set on the spawned
//!     process. We inject the hot-reloaded provider key (see [`cold_start`]).
//!   * **MCP: http/sse only.** Grok rejects stdio MCP entries; [`grok_acceptable_mcp`]
//!     drops any server carrying a `command` (stdio) and passes the rest. We do
//!     NOT backfill stdio `env` (grok rejects that with `-32602 Invalid params`).
//!   * **Models** come back in the `models:{currentModelId,availableModels}`
//!     shape (parsed by [`parse_session_models`]). `availableModels` is empty
//!     pre-auth — the catalog's `default_models: GROK_MODELS` covers that case.
//!
//! Binary resolution ([`resolve_grok_bin`]) prefers `~/.local/bin/grok` (grok's
//! installer target, which may be off a GUI PATH), falling back to PATH.
//! Runtime model selection (`session/set_config_option`) and session resume
//! (`session/load`) work as in the other forked ACP bridges.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use fleetify_core::process::tokio_command;
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

pub use super::acp::forks::{models_to_json, ModelInfo};
use super::acp::forks::{
    parse_session_models, permission_mode_to_session_mode, pick_permission_option,
    select_model_to_apply, tokens_from_prompt_result, translate_session_update,
};
use super::acp::AcpClient;
use super::{BridgeContext, BridgeEvent};
use crate::providers::cli_auth::resolve_grok_bin;
use crate::services::cli_sessions::spawned::SpawnedPid;

/// Seconds to wait for the ACP `initialize` response before declaring the
/// subprocess hung (parity with the other ACP bridges).
const INIT_TIMEOUT_SECS: u64 = 30;

/// grok's ACP accepts only http/sse MCP servers (no stdio). Drop any entry that
/// carries a `command` (stdio); keep http/sse. Non-array / empty → empty (pass []).
fn grok_acceptable_mcp(servers: &serde_json::Value) -> Vec<serde_json::Value> {
    servers
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|s| s.get("command").is_none())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Grok's ACP returns a bare `-32603 Internal error` (no `data.details`) for a
/// few server-side conditions — most often the selected model not being enabled
/// on the account/plan, but also a rejected request or a transient backend
/// fault. When the formatted error carries no actionable detail, append a short,
/// non-asserting hint so the chat isn't a dead end. If Grok DID send a detail
/// (surfaced as `… — <detail>` by `format_acp_error`), leave it untouched.
fn enrich_grok_prompt_error(formatted: &str) -> String {
    let opaque = formatted.contains("-32603") && !formatted.contains(" — ");
    if opaque {
        format!(
            "{formatted}. Grok returned no detail — the selected model may not be \
             enabled on your xAI plan, or the request was rejected server-side. \
             Try a different Grok model, or check your account at https://console.x.ai."
        )
    } else {
        formatted.to_string()
    }
}

/// Discover Grok's model catalog WITHOUT starting a chat turn: spawn
/// `grok agent stdio`, run the ACP handshake (with the `XAI_API_KEY` env
/// injected so `session/new` doesn't 401), open a throwaway session, read its
/// `availableModels`, and shut down. Used by the `/agents/{id}/models`
/// discovery endpoint to populate the picker before any chat session has
/// cold-started. `availableModels` is empty until the key is present + valid;
/// the caller then falls back to the static catalog entries (`GROK_MODELS`).
/// `key` is the saved Grok key (`keys::get_key("grok")`), read by the caller,
/// which notes a sign-in refusal against the key Grok was actually given.
pub async fn list_models(project_path: &str, key: Option<String>) -> Result<Vec<ModelInfo>> {
    let bin = resolve_grok_bin().ok_or_else(|| anyhow!("grok not found"))?;
    let cwd_raw = if project_path.is_empty() {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string())
    } else {
        project_path.to_string()
    };
    let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw))
        .to_string_lossy()
        .into_owned();

    let mut cmd = tokio_command(&bin);
    cmd.arg("agent")
        .arg("stdio")
        .current_dir(&cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // Auth: grok needs XAI_API_KEY on the process env; its ACP `authenticate`
    // is non-functional and `session/new` 401s without the key.
    if let Some(key) = key {
        cmd.env("XAI_API_KEY", key);
    }

    let mut proc =
        super::acp::spawn_agent(&mut cmd).map_err(|e| anyhow!("grok not found ({e})"))?;
    // Grok may count the probe's session among the open ones: the sessions
    // listing leaves it out by this process (`cli_sessions::grok`).
    let _own_process = SpawnedPid::register(proc.id());
    let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    if let Some(stderr) = proc.stderr.take() {
        super::stderr_tail::drain_lines(stderr, |_| {});
    }

    let client = Arc::new(AcpClient::new());
    client.attach(stdout, stdin).await?;
    let caps = json!({ "fs": { "readTextFile": true, "writeTextFile": true } });
    // Hang up whatever Grok answers (signed out, it refuses the session),
    // then end its process tree (see `end_process_tree`).
    let result = client
        .probe_session(
            caps,
            &cwd,
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        )
        .await;
    super::end_process_tree(&mut proc).await;
    let result = result?;
    if let Some(sid) = result.get("sessionId").and_then(|v| v.as_str()) {
        forget_probe_session(&bin, sid).await;
    }
    let (_current, models) = parse_session_models(&result);
    Ok(models)
}

/// Delete the empty session a model probe's `session/new` saved. Grok keeps
/// every session it opens under `~/.grok/sessions/<cwd>/`, so each probe
/// (now one at every start, see `prewarm_agent_models`) would leave an
/// untitled, message-less entry in the user's Grok history. Best effort.
async fn forget_probe_session(bin: &str, session_id: &str) {
    // An id Grok itself returned; checked so it can't pass as a flag.
    if uuid::Uuid::parse_str(session_id).is_err() {
        return;
    }
    let mut cmd = tokio_command(bin);
    cmd.args(["sessions", "delete", session_id])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(std::time::Duration::from_secs(15), cmd.status()).await {
        Ok(Ok(status)) if status.success() => {}
        Ok(Ok(status)) => {
            tracing::debug!(%status, "grok: couldn't delete the model probe's session")
        }
        Ok(Err(e)) => tracing::debug!("grok: couldn't run `sessions delete`: {e}"),
        Err(_) => tracing::debug!("grok: `sessions delete` timed out"),
    }
}

/// Returns `true` when `mode` means "auto-allow all tool calls" for the Grok
/// bridge — i.e. no permission dialog should be shown. Factored out so it can
/// be unit-tested independently of the async closure.
fn grok_is_bypass(mode: &str) -> bool {
    matches!(
        mode,
        "bypassPermissions" | "dontAsk" | "dangerouslySkipPermissions" | "agent"
    )
}

// ── Bridge state (Arc'd so handlers can hold a reference) ────────
struct State {
    client: Arc<AcpClient>,
    /// Process handle so `abort()`/drop can SIGKILL the subprocess.
    _proc: Child,
    /// `_proc` registered as Fleetify's own while the state lives, so the
    /// sessions listing never takes this session for one open in a
    /// terminal (`cli_sessions::grok`).
    _own_process: SpawnedPid,
    /// ACP session id returned by `session/new`.
    acp_session_id: String,
    /// Currently-applied model id (after any `set_config_option`).
    current_model_id: String,
    /// Models Grok offered for this session — surfaced to the renderer
    /// for the live model picker.
    available_models: Vec<ModelInfo>,
}

pub struct GrokCliBridge {
    pub session_id: String,
    pub project_path: String,
    pub permission_mode: String,
    pub model_name: Option<String>,
    /// Reasoning-effort lever, applied via the `effort` config option when
    /// the active model exposes one (best-effort — ignored otherwise).
    pub effort: Option<String>,
    /// Same gating as the other CLI bridges — staff sessions skip the live
    /// permission dialog (they only call read-only tools).
    pub is_staff: bool,
    pub agent_template: Option<String>,
    /// No MCP servers at all, not even Fleet's built-ins: a side question's
    /// read-only turn. Off for every other turn.
    pub no_mcp: bool,
    /// The MCP entries of the servers attached to the session
    /// ([`ServerEntry`](crate::services::mcp_dispatch::ServerEntry)): none
    /// for staff or a container turn.
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,
    /// Prior Grok ACP session id to resume via `session/load` instead of
    /// `session/new`. The chat router sets this from the persisted
    /// `session.claude_session_id` (which our `Init` event populated on the
    /// previous turn), mirroring the Claude bridge's resume wiring.
    pub resume_session_id: Option<String>,
    /// Live tool-permission callback wired by the chat router. When set and
    /// the mode is not a bypass mode, Grok's `session/request_permission`
    /// routes through here to the renderer's dialog.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Per-tool allow/deny overlay from `session.tool_overrides`. Keys and
    /// values are lowercased. Empty (the default) means no overrides apply.
    pub tool_overrides: std::collections::HashMap<String, String>,
    aborted: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

impl GrokCliBridge {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        permission_mode: impl Into<String>,
        model_name: Option<String>,
        effort: Option<String>,
        is_staff: bool,
        agent_template: Option<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            permission_mode: permission_mode.into(),
            model_name,
            effort,
            is_staff,
            agent_template,
            no_mcp: false,
            servers: Vec::new(),
            resume_session_id: None,
            permission_handler: None,
            tool_overrides: std::collections::HashMap::new(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_permission_handler(
        mut self,
        handler: super::permission::PermissionHandler,
    ) -> Self {
        self.permission_handler = Some(handler);
        self
    }

    /// Models Grok offered for the current session (empty until the
    /// session is cold-started). Used by the renderer's live model picker.
    pub async fn available_models(&self) -> Vec<ModelInfo> {
        self.state
            .lock()
            .await
            .as_ref()
            .map(|s| s.available_models.clone())
            .unwrap_or_default()
    }

    /// Switch the live session's model via `session/set_config_option`.
    /// Returns the refreshed model list. Errors if not started.
    pub async fn set_model(&self, model_id: &str) -> Result<Vec<ModelInfo>> {
        let models = self.set_config("model", model_id).await?;
        // Guarantee current reflects the pick even if the agent's response
        // omitted the model id.
        let mut guard = self.state.lock().await;
        if let Some(st) = guard.as_mut() {
            if st.current_model_id != model_id {
                st.current_model_id = model_id.to_string();
            }
        }
        Ok(models)
    }

    /// Set an arbitrary Grok session config option (`model`, `effort`,
    /// `mode`, …) on the live session via `session/set_config_option`,
    /// returning the refreshed model list (changing the model can change the
    /// available list). Errors if the session isn't started.
    pub async fn set_config(&self, config_id: &str, value: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Grok session not started"))?;
        let resp = st
            .client
            .call(
                "session/set_config_option",
                json!({ "sessionId": st.acp_session_id, "configId": config_id, "value": value }),
            )
            .await?;
        let (cur, list) = parse_session_models(&resp);
        if !cur.is_empty() {
            st.current_model_id = cur;
        }
        if !list.is_empty() {
            st.available_models = list;
        }
        Ok(st.available_models.clone())
    }

    /// Lazily spawn `grok agent stdio`, run the ACP handshake (no
    /// `authenticate` — auth is via the injected `XAI_API_KEY` env), create the
    /// session, and apply model / mode. Idempotent.
    async fn cold_start(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }

        let cwd_raw = if self.project_path.is_empty() {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".to_string())
        } else {
            self.project_path.clone()
        };
        let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw))
            .to_string_lossy()
            .into_owned();

        // Where this turn runs: here, in a container (and what must hold
        // before a container turn is worth spawning), or on a server (see
        // `bridges::spawn`).
        let place = super::spawn::place(
            &self.session_id,
            &self.project_path,
            "grok-build",
            mount_credentials,
        )
        .await?;

        let (mut cmd, in_container, told_cwd) = match &place {
            // On a server: the binary the turn's check found, in the run's
            // folder, with nothing of this machine's account. The key grok
            // needs there is the one the turn's check forwards (§9.4), only
            // when the server takes keys from here and grok isn't signed in
            // on it; `server_command` adds it.
            super::spawn::Place::Server { run, program } => (
                super::spawn::server_command(
                    &self.session_id,
                    run,
                    program,
                    &["agent".to_string(), "stdio".to_string()],
                    &[],
                )
                .await?,
                false,
                run.workdir.clone(),
            ),
            super::spawn::Place::Here(super::spawn::SpawnPlan {
                target,
                in_container,
                preflight,
            }) => {
                let bin = resolve_grok_bin().unwrap_or_else(|| "grok".to_string());
                // Env is collected before the argv exists: in a container it
                // becomes `-e` flags ahead of the container id, and setting it
                // on the Command afterwards would attach it to the docker
                // client instead of to grok.
                let mut envs: Vec<(String, String)> = Vec::new();
                // Multi-account isolation (no-op for the System account).
                // Host-only — HOME/XDG overrides name host paths.
                if !*in_container {
                    envs.extend(account_env.iter().cloned());
                }
                // Auth: grok's ACP `authenticate` is non-functional —
                // `session/new` errors `-32000 "Authentication required"`
                // unless XAI_API_KEY is set on the process. Inject the
                // hot-reloaded provider key here. Pushed AFTER account_env so
                // a labeled-account override wins if it ever sets one. This
                // one DOES cross into the container: it is the only
                // credential grok can use there, and the key is the whole
                // point.
                if let Some(key) = crate::providers::keys::get_key("grok") {
                    envs.push(("XAI_API_KEY".to_string(), key));
                }
                // Credentials that crossed the boundary (Tier A). Empty on
                // the host.
                envs.extend(preflight.envs.iter().cloned());

                let mut args = vec!["agent".to_string(), "stdio".to_string()];
                args.extend(preflight.args.iter().cloned());

                let cmd = crate::services::container::spawn::command(
                    &crate::services::container::spawn::SpawnRequest {
                        target,
                        provider_id: "grok-build",
                        host_program: &bin,
                        args: &args,
                        envs: &envs,
                        cwd: &cwd,
                        pipe_stdin: true,
                    },
                )?;
                // The cwd grok is TOLD about, which is not the one docker
                // got. `-w` already put the process inside; session/new and
                // session/load name the directory a second time over the
                // protocol, and the host path does not exist on grok's side
                // of the boundary.
                let told = crate::services::container::spawn::agent_workdir(target, &cwd);
                (cmd, *in_container, told)
            }
        };

        let on_server = place.server().is_some();
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            if on_server {
                anyhow!("Couldn't start Grok Build on the server ({e}).")
            } else {
                anyhow!(
                    "Grok CLI not found ({e}). Install: curl -fsSL https://x.ai/cli/install.sh | bash"
                )
            }
        })?;
        let own_process = SpawnedPid::register(proc.id());

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for grok agent stdio"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for grok agent stdio"))?;
        if let Some(stderr) = proc.stderr.take() {
            super::stderr_tail::drain_lines(stderr, |line| {
                tracing::debug!(target: "grok.stderr", "{line}");
            });
        }

        let client = Arc::new(AcpClient::new());
        client.attach(stdout, stdin).await?;

        // Permission routing — bypass auto-allows, a wired handler asks the
        // renderer, neither auto-denies. The returned `optionId` is matched
        // by `kind` against the request's own options (see pick_*).
        // Per-tool overrides (tool_overrides) are consulted FIRST and
        // short-circuit the mode/handler logic when present.
        let perm_mode = self.permission_mode.clone();
        let perm_handler = self.permission_handler.clone();
        let overrides = self.tool_overrides.clone();
        client
            .on_permission_request(Arc::new(move |params: Value| {
                let bypass = grok_is_bypass(perm_mode.as_str());
                let handler = perm_handler.clone();
                let overrides = overrides.clone();
                Box::pin(async move {
                    let options = params.get("options").cloned().unwrap_or(Value::Null);
                    // Extract tool name before bypass/handler check so the override
                    // can short-circuit regardless of mode.
                    let tool_name = params
                        .get("toolCall")
                        .and_then(|tc| {
                            tc.get("title")
                                .or_else(|| tc.get("kind"))
                                .or_else(|| tc.get("name"))
                        })
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    // Per-tool override takes priority over mode logic. It
                    // matches the request's kind, not the agent's title.
                    let approve = if let Some(forced) =
                        super::acp_override_decision(&overrides, params.get("toolCall"))
                    {
                        forced
                    } else if bypass {
                        true
                    } else if let Some(h) = handler {
                        h(tool_name, params.clone()).await
                    } else {
                        tracing::warn!(
                            target: "grok.permission",
                            "auto-denied permission — no permission_handler wired"
                        );
                        false
                    };
                    let option_id =
                        pick_permission_option(&options, approve).unwrap_or_else(|| {
                            if approve {
                                "allow_once".into()
                            } else {
                                "reject_once".into()
                            }
                        });
                    Ok(json!({ "outcome": { "outcome": "selected", "optionId": option_id } }))
                })
            }))
            .await;

        // fs read/write scoped to the project dir; none on a server, whose
        // files aren't here (the agent uses its own tools there).
        let project = place.fs_root(&self.project_path).to_string();
        let project_read = project.clone();
        client
            .on_fs_read(Arc::new(move |params: Value| {
                let project = project_read.clone();
                Box::pin(async move {
                    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    if path.is_empty() {
                        return Err(anyhow!("path is required"));
                    }
                    let target = super::acp::resolve_in_project(&project, path)?;
                    let body = tokio::fs::read_to_string(&target)
                        .await
                        .map_err(|e| anyhow!("read {path}: {e}"))?;
                    Ok(json!({ "content": body }))
                })
            }))
            .await;
        let project_write = project.clone();
        client
            .on_fs_write(Arc::new(move |params: Value| {
                let project = project_write.clone();
                Box::pin(async move {
                    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    let content = params.get("content").and_then(|v| v.as_str()).unwrap_or("");
                    if path.is_empty() {
                        return Err(anyhow!("path is required"));
                    }
                    let target = super::acp::resolve_in_project(&project, path)?;
                    if let Some(parent) = target.parent() {
                        let _ = tokio::fs::create_dir_all(parent).await;
                    }
                    tokio::fs::write(&target, content)
                        .await
                        .map_err(|e| anyhow!("write {path}: {e}"))?;
                    Ok(json!({}))
                })
            }))
            .await;

        // Handshake. Grok needs NO `authenticate` — the injected XAI_API_KEY on
        // the process env authenticates `session/new` (verified against grok
        // v0.2.56; protocolVersion 1 matches `AcpClient::initialize`).
        let client_caps = super::acp::fs_capabilities(&project);
        // A read-only server: whatever isn't a read is turned down.
        if place.read_only() {
            client.deny_writes().await;
        }
        let init = tokio::time::timeout(
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
            client.initialize(client_caps),
        )
        .await
        .map_err(|_| {
            anyhow!("Grok timed out after {INIT_TIMEOUT_SECS}s. Check that `grok agent stdio` runs locally.")
        })??;

        // Mount the merged MCP map (user registry + fleet built-ins) over ACP.
        // Grok accepts ONLY http/sse MCP servers — `grok_acceptable_mcp` drops
        // every stdio entry (one with a `command`). We do NOT backfill stdio
        // `env` (grok rejects that with `-32602 Invalid params`).
        // The attached servers' entries go only to a Grok that advertises
        // http MCP in `initialize`; with servers attached and none, the turn
        // fails saying so. On a server: only the attached servers, through
        // the tunnel (http entries all, which grok takes).
        let mcp_caps = crate::services::mcp_dispatch::acp_mcp_caps(&init);
        super::mcp::require_http_mcp(
            "Grok Build",
            !self.no_mcp && !self.servers.is_empty(),
            &mcp_caps,
        )?;
        let mcp_servers = match place.server() {
            // a side question gets none
            _ if self.no_mcp => Value::Array(Vec::new()),
            Some(run) => crate::services::mcp_dispatch::acp_server_entries_for(
                &mcp_caps,
                Value::Array(grok_acceptable_mcp(&super::mcp::server_acp_servers(
                    &self.servers,
                    run,
                ))),
            ),
            None => {
                let mcp_map = self.mcp_map();
                let servers = crate::services::mcp_dispatch::acp_server_entries_for(
                    &mcp_caps,
                    Value::Array(grok_acceptable_mcp(
                        &crate::services::mcp_dispatch::to_acp_servers(&mcp_map),
                    )),
                );
                super::mcp::host_only(&self.session_id, in_container, servers)
            }
        };

        // Resume a prior Grok session via `session/load` when we have its id,
        // falling back to `session/new` if the load fails (e.g. the session was
        // pruned). `session/load` replays history as `session/update`
        // notifications, which we intentionally drop here: cold start runs
        // before the per-turn update handler is wired and the Fleet DB already
        // holds the transcript.
        let cwd = told_cwd;

        let resume = self.resume_session_id.clone().filter(|s| !s.is_empty());
        let new_session = |servers: Value| {
            let client = client.clone();
            let cwd = cwd.clone();
            async move {
                let resp = client
                    .call("session/new", json!({ "cwd": cwd, "mcpServers": servers }))
                    .await
                    .map_err(|e| anyhow!("session/new failed: {e}"))?;
                let sid = resp
                    .get("sessionId")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .ok_or_else(|| anyhow!("session/new: missing sessionId"))?;
                Ok::<(String, Value), anyhow::Error>((sid, resp))
            }
        };
        let (acp_session_id, setup_res) = match resume {
            Some(rid) => {
                match client
                    .call(
                        "session/load",
                        json!({ "sessionId": rid, "cwd": cwd, "mcpServers": mcp_servers.clone() }),
                    )
                    .await
                {
                    Ok(resp) => (rid, resp),
                    Err(e) => {
                        tracing::warn!(target: "grok", "session/load failed ({e}); starting fresh");
                        new_session(mcp_servers).await?
                    }
                }
            }
            None => new_session(mcp_servers).await?,
        };
        let (mut current_model_id, mut available_models) = parse_session_models(&setup_res);

        // Apply the requested model if it differs and is offered.
        if let Some(model) = select_model_to_apply(
            self.model_name.as_deref(),
            &current_model_id,
            &available_models,
        ) {
            match client
                .call(
                    "session/set_config_option",
                    json!({ "sessionId": acp_session_id, "configId": "model", "value": model }),
                )
                .await
            {
                Ok(resp) => {
                    let (cur, list) = parse_session_models(&resp);
                    if !cur.is_empty() {
                        current_model_id = cur;
                    }
                    if !list.is_empty() {
                        available_models = list;
                    }
                }
                Err(e) => tracing::warn!(target: "grok", "set model failed: {e}"),
            }
        }

        // Apply session mode (plan) and effort — both best-effort.
        if let Some(mode) = permission_mode_to_session_mode(&self.permission_mode) {
            let _ = client
                .call(
                    "session/set_config_option",
                    json!({ "sessionId": acp_session_id, "configId": "mode", "value": mode }),
                )
                .await;
        }
        if let Some(effort) = &self.effort {
            let _ = client
                .call(
                    "session/set_config_option",
                    json!({ "sessionId": acp_session_id, "configId": "effort", "value": effort }),
                )
                .await;
        }

        *guard = Some(State {
            client,
            _proc: proc,
            _own_process: own_process,
            acp_session_id,
            current_model_id,
            available_models,
        });
        Ok(())
    }

    pub async fn send_message(
        &self,
        msg: &str,
        ctx: BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        self.aborted.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<BridgeEvent>(32);
        let bridge_tx = tx.clone();

        if ctx.model_override.is_some() {
            tracing::debug!(
                target: "grok",
                "model_override applied at session level via set_config_option, not per-message"
            );
        }

        let session_id = self.session_id.clone();
        let state_mu = self.state.clone();
        let aborted = self.aborted.clone();
        let msg_owned = msg.to_string();
        let needs_cold_start = state_mu.lock().await.is_none();
        let cold_starter = if needs_cold_start {
            Some(self.cold_start_fut(ctx.account_env.clone(), ctx.container_mount_credentials))
        } else {
            None
        };

        tokio::spawn(async move {
            if let Some(fut) = cold_starter {
                if let Err(e) = fut.await {
                    // Not signed in → ask the renderer to run `grok login` and
                    // resume, instead of surfacing a dead-end error. Any other
                    // failure stays a hard error.
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "grok-build",
                            &e.to_string(),
                            format!("Grok start-up failed: {e}"),
                        ))
                        .await;
                    let _ = bridge_tx
                        .send(BridgeEvent::Status {
                            status: "done".into(),
                        })
                        .await;
                    return;
                }
            }

            let (client, acp_sid, model_label, models_json) = {
                let g = state_mu.lock().await;
                match g.as_ref() {
                    Some(s) => (
                        s.client.clone(),
                        s.acp_session_id.clone(),
                        s.current_model_id.clone(),
                        models_to_json(&s.available_models),
                    ),
                    None => {
                        let _ = bridge_tx
                            .send(BridgeEvent::Error {
                                error: "Grok bridge: cold start did not initialise".into(),
                            })
                            .await;
                        let _ = bridge_tx
                            .send(BridgeEvent::Status {
                                status: "done".into(),
                            })
                            .await;
                        return;
                    }
                }
            };

            let _ = bridge_tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            let _ = bridge_tx
                .send(BridgeEvent::Init {
                    session_id: session_id.clone(),
                    claude_session_id: Some(acp_sid.clone()),
                    model: if model_label.is_empty() {
                        "grok".into()
                    } else {
                        model_label.clone()
                    },
                    tools_count: 0,
                })
                .await;

            // Surface Grok's live model list so the composer can render a
            // picker + round-trip a `model_switch`. Skip when empty.
            if models_json.as_array().is_some_and(|a| !a.is_empty()) {
                let _ = bridge_tx
                    .send(BridgeEvent::AvailableModels {
                        models: models_json,
                        current: model_label.clone(),
                    })
                    .await;
            }

            let cost_acc = Arc::new(Mutex::new(None::<f64>));
            let event_tx = bridge_tx.clone();
            let acc_clone = cost_acc.clone();
            let aborted_h = aborted.clone();
            client
                .on_session_update(Arc::new(move |params: Value| {
                    let event_tx = event_tx.clone();
                    let acc = acc_clone.clone();
                    let aborted = aborted_h.clone();
                    Box::pin(async move {
                        translate_session_update(params, &event_tx, &acc, &aborted).await;
                    })
                }))
                .await;

            let content = json!([{ "type": "text", "text": msg_owned }]);
            let prompt_res = client.session_prompt(&acp_sid, content).await;

            if let Ok(result) = &prompt_res {
                let (input, output) = tokens_from_prompt_result(result);
                let cost_usd = cost_acc.lock().await.unwrap_or(0.0);
                if input + output > 0 || cost_usd > 0.0 {
                    let _ = bridge_tx
                        .send(BridgeEvent::Cost {
                            usage: json!({
                                "input_tokens": input,
                                "output_tokens": output,
                                "cache_read_tokens": 0,
                                "cache_write_tokens": 0,
                            }),
                            cost_usd,
                            model: model_label.clone(),
                        })
                        .await;
                }
            }

            // A stopped turn's stream closes under it (on a server, Stop ends
            // the run's ssh): that is the stop, not a failure to show.
            if let (Err(e), false) = (&prompt_res, aborted.load(Ordering::SeqCst)) {
                let formatted = format!("Grok prompt failed: {e}");
                // Log at ERROR with session context — the raw JSON-RPC error was
                // already logged by the ACP layer (`target: "acp"`); this gives
                // the grok-attributed, human-readable line in the backend log.
                tracing::error!(target: "grok", session = %session_id, "{formatted}");
                // An expired session ("Authentication required — your session
                // has expired") is a sign-in, not a dead end.
                let _ = bridge_tx
                    .send(BridgeEvent::sign_in_or_error(
                        "grok-build",
                        &formatted,
                        enrich_grok_prompt_error(&formatted),
                    ))
                    .await;
            }

            let _ = bridge_tx
                .send(BridgeEvent::Status {
                    status: "done".into(),
                })
                .await;
        });

        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        let g = self.state.lock().await;
        if let Some(state) = g.as_ref() {
            let _ = state.client.session_cancel(&state.acp_session_id).await;
        }
    }

    /// The MCP servers this bridge hands Grok, by name: the session's (user
    /// registry + Fleet's built-ins), none for a side question.
    pub(crate) fn mcp_map(&self) -> std::collections::BTreeMap<String, Value> {
        if self.no_mcp {
            Default::default()
        } else {
            crate::services::mcp_dispatch::build_session_map(
                &self.session_id,
                self.is_staff,
                self.agent_template.as_deref(),
                &self.servers,
            )
        }
    }

    fn cold_start_fut(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let bridge = self.cold_start_copy();
        Box::pin(async move { bridge.cold_start(account_env, mount_credentials).await })
    }

    /// The bridge a cold start runs on: this one's session and settings, with
    /// an abort flag of its own.
    pub(crate) fn cold_start_copy(&self) -> Self {
        GrokCliBridge {
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            effort: self.effort.clone(),
            is_staff: self.is_staff,
            agent_template: self.agent_template.clone(),
            no_mcp: self.no_mcp,
            servers: self.servers.clone(),
            resume_session_id: self.resume_session_id.clone(),
            permission_handler: self.permission_handler.clone(),
            tool_overrides: self.tool_overrides.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
