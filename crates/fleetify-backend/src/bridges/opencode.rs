//! OpenCode CLI bridge over the Agent Client Protocol (ACP).
//!
//! Drives `opencode acp` (a JSON-RPC 2.0 / nd-JSON ACP server over stdio,
//! `opencode.ai/docs/acp`). Shares the transport-agnostic [`AcpClient`] with
//! the Gemini bridge; the differences from Gemini, all verified against a live
//! `opencode acp` of OpenCode 2.4.5, are:
//!
//!   * **No `authenticate` call.** OpenCode 2 keeps provider credentials in
//!     its own database (`~/.local/share/opencode/opencode.db`, into which it
//!     imports OpenCode 1's `auth.json` once); its free `opencode/*` models
//!     work with zero credentials, so `session/new` + `session/prompt` succeed
//!     without an ACP-level auth step. A prompt that needs a credential
//!     OpenCode lacks fails with ACP's `auth_required`.
//!   * **A server of its own.** `opencode acp` starts a private OpenCode
//!     server, never the background service OpenCode 2's other commands
//!     share, and exits when its stdin closes.
//!   * **Runtime model selection** via `session/set_config_option`
//!     (`configId: "model"`) — OpenCode returns the available model list +
//!     current model among the `session/new` result's `configOptions`, and
//!     lets us switch at any point. (Gemini cannot switch a live session's
//!     model.) `mode` (build, plan) and, for a model with variants, `effort`
//!     are config options too.
//!   * **`usage_update`** carries `{used, size, cost:{amount}}` (OpenCode's own
//!     computed cost) rather than Gemini's `input_tokens`/`output_tokens`
//!     shape; per-turn token counts come on the `session/prompt` response.
//!
//! The merged MCP map (user registry + fleet built-ins) is attached over ACP
//! stdio — the mandatory baseline transport, which OpenCode accepts once each
//! stdio entry carries an `env` field (see [`ensure_stdio_env`]). Prior
//! sessions resume via `session/load`. Not yet wired: image inputs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

pub use super::acp::forks::{models_to_json, ModelInfo};
use super::acp::forks::{
    parse_session_models, permission_mode_to_session_mode, pick_permission_option,
    select_model_to_apply, tokens_from_prompt_result, translate_session_update,
};
use super::acp::AcpClient;
use super::mcp::ensure_stdio_env;
use super::{BridgeContext, BridgeEvent};

/// Seconds to wait for the ACP `initialize` response before declaring the
/// subprocess hung (parity with the Gemini bridge).
const INIT_TIMEOUT_SECS: u64 = 30;

// ── Bridge state (Arc'd so handlers can hold a reference) ────────
struct State {
    client: Arc<AcpClient>,
    /// Process handle so `abort()`/drop can SIGKILL the subprocess.
    _proc: Child,
    /// ACP session id returned by `session/new`.
    acp_session_id: String,
    /// Currently-applied model id (after any `set_config_option`).
    current_model_id: String,
    /// Models OpenCode offered for this session — surfaced to the renderer
    /// for the live model picker (Phase 2).
    available_models: Vec<ModelInfo>,
}

/// OpenCode's config on a server whose policy isn't Full, passed as
/// `OPENCODE_CONFIG_CONTENT`, which outranks the user's and the project's
/// config there: edits, shell commands and web fetches ask, in both its
/// agents. Its plan agent runs shell commands without asking (OpenCode
/// 1.19), so plan mode alone holds neither a read-only server, where
/// Fleetify turns down every request that isn't a read
/// (`AcpClient::deny_writes`), nor an ask-first one, where the user
/// answers. With it, `build` asks too, which is why an ask-first server
/// runs OpenCode in `build` (`policy::server_modes`).
///
/// One shape serves OpenCode 1 and 2, so no version check is needed (the
/// bridge has none: Fleetify tells the two apart only where a command
/// differs, `opencode models --standalone`). OpenCode 2 still reads OpenCode 1's
/// `permission` keys, at the top and per agent, and turns `bash` into its
/// own `shell` action: checked against 2.4.5's `opencode debug agents`,
/// where this config leaves `edit`, `shell` and `webfetch` at `ask` in
/// `build`, `plan` and the sub-agents, and its plan agent runs shell
/// commands unasked without it, as OpenCode 1's did.
const SERVER_ASKING_CONFIG: &str = r#"{"permission":{"edit":"ask","bash":"ask","webfetch":"ask"},"agent":{"build":{"permission":{"edit":"ask","bash":"ask","webfetch":"ask"}},"plan":{"permission":{"edit":"ask","bash":"ask","webfetch":"ask"}}}}"#;

/// The env OpenCode starts with on a server with `policy`: the asking
/// config ([`SERVER_ASKING_CONFIG`]) unless the server lets agents act
/// freely.
fn server_envs(policy: crate::services::remote::model::Policy) -> Vec<(String, String)> {
    match policy {
        crate::services::remote::model::Policy::Full => Vec::new(),
        _ => vec![(
            "OPENCODE_CONFIG_CONTENT".to_string(),
            SERVER_ASKING_CONFIG.to_string(),
        )],
    }
}

pub struct OpenCodeBridge {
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
    /// Prior OpenCode ACP session id to resume via `session/load` instead of
    /// `session/new`. The chat router sets this from the persisted
    /// `session.claude_session_id` (which our `Init` event populated on the
    /// previous turn), mirroring the Claude bridge's resume wiring.
    pub resume_session_id: Option<String>,
    /// Live tool-permission callback wired by the chat router. When set and
    /// the mode is not a bypass mode, OpenCode's `session/request_permission`
    /// routes through here to the renderer's dialog.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Per-tool allow/deny overlay from `session.tool_overrides`. Keys and
    /// values are lowercased. Empty (the default) means no overrides apply.
    pub tool_overrides: std::collections::HashMap<String, String>,
    /// The Staff Agent's orchestrator prompt.
    /// ACP has no system-prompt slot, so each turn sends it as a leading text
    /// block ahead of the user's text, as the Hermes bridge does. `None` for
    /// every other session.
    pub system_prompt: Option<String>,
    aborted: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

impl OpenCodeBridge {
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
            system_prompt: None,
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

    /// Models OpenCode offered for the current session (empty until the
    /// session is cold-started). Used by the renderer's live model picker.
    pub async fn available_models(&self) -> Vec<ModelInfo> {
        self.state
            .lock()
            .await
            .as_ref()
            .map(|s| s.available_models.clone())
            .unwrap_or_default()
    }

    /// Switch the live session's model via `session/set_config_option`
    /// (Phase 2). Returns the refreshed model list. Errors if not started.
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

    /// Set an arbitrary OpenCode session config option (`model`, `effort`,
    /// `mode`, …) on the live session via `session/set_config_option`,
    /// returning the refreshed model list (changing the model can change the
    /// available list). Errors if the session isn't started.
    pub async fn set_config(&self, config_id: &str, value: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("OpenCode session not started"))?;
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

    /// Lazily spawn `opencode acp`, run the ACP handshake (no `authenticate`),
    /// create the session, and apply model / mode / effort. Idempotent.
    async fn cold_start(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        // Where this turn runs: here, in a container (and what must hold
        // before a container turn is worth spawning), or on a server (see
        // `bridges::spawn`).
        let place = super::spawn::place(
            &self.session_id,
            &self.project_path,
            "opencode",
            mount_credentials,
        )
        .await?;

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

        let (mut cmd, in_container, told_cwd) = match &place {
            // On a server: the binary the turn's check found, in the run's
            // folder, with nothing of this machine's account.
            super::spawn::Place::Server { run, program } => (
                super::spawn::server_command(
                    &self.session_id,
                    run,
                    program,
                    &["acp".to_string()],
                    &server_envs(run.connection.policy),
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
                // Where detection and model discovery found it too: PATH,
                // else the dir OpenCode's installer uses, which a desktop
                // app's PATH lacks.
                let bin = crate::providers::cli_auth::resolve_bin("opencode", "opencode")
                    .unwrap_or_else(|| "opencode".to_string());
                // Multi-account isolation (no-op for the System account).
                // OpenCode reads XDG paths, which `account_env` relocates
                // alongside HOME — host paths all, so they stop at the
                // container boundary. Inside, opencode reads its own data
                // dir (`~/.local/share/opencode`).
                let mut envs: Vec<(String, String)> = if *in_container {
                    Vec::new()
                } else {
                    account_env.clone()
                };
                // Credentials that crossed the boundary (Tier A). Empty on
                // the host.
                envs.extend(preflight.envs.iter().cloned());

                let mut args = vec!["acp".to_string()];
                args.extend(preflight.args.iter().cloned());

                let cmd = crate::services::container::spawn::command(
                    &crate::services::container::spawn::SpawnRequest {
                        target,
                        provider_id: "opencode",
                        host_program: &bin,
                        args: &args,
                        envs: &envs,
                        cwd: &cwd,
                        // ACP is long-lived JSON-RPC over stdin; `docker
                        // exec -i` carries it only because this is on.
                        pipe_stdin: true,
                    },
                )?;
                // The cwd opencode is TOLD about, which is not the one docker
                // got: `-w` already put the process inside; `session/new` and
                // `session/load` name the directory a second time over the
                // protocol, and the host path does not exist on opencode's
                // side.
                let told = crate::services::container::spawn::agent_workdir(target, &cwd);
                (cmd, *in_container, told)
            }
        };

        let on_server = place.server().is_some();
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            if on_server {
                anyhow!("Couldn't start OpenCode on the server ({e}).")
            } else {
                anyhow!("OpenCode CLI not found ({e}). Install: npm install -g @opencode/cli")
            }
        })?;

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for opencode acp"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for opencode acp"))?;
        if let Some(stderr) = proc.stderr.take() {
            super::stderr_tail::drain_lines(stderr, |line| {
                tracing::debug!(target: "opencode.stderr", "{line}");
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
                let bypass = matches!(
                    perm_mode.as_str(),
                    "bypassPermissions" | "dontAsk" | "dangerouslySkipPermissions"
                );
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
                            target: "opencode.permission",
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

        // Handshake. OpenCode needs NO `authenticate` — free models work and
        // paid credentials come from OpenCode's own database, out of band.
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
            anyhow!("OpenCode timed out after {INIT_TIMEOUT_SECS}s. Check that `opencode acp` runs locally.")
        })??;

        // Mount the merged MCP map (user registry + fleet built-ins) over
        // ACP. OpenCode supports stdio MCP (the ACP baseline transport);
        // `to_acp_servers` emits the right shape and `ensure_stdio_env`
        // backfills the `env` field OpenCode requires on stdio entries.
        // The attached servers' entries go only to an agent that advertises
        // http MCP in `initialize`; with servers attached and none, the turn
        // fails saying so. On a server: only the attached servers, through
        // the tunnel.
        let mcp_caps = crate::services::mcp_dispatch::acp_mcp_caps(&init);
        super::mcp::require_http_mcp(
            "OpenCode",
            !self.no_mcp && !self.servers.is_empty(),
            &mcp_caps,
        )?;
        let mcp_servers = match place.server() {
            // a side question gets none
            _ if self.no_mcp => Value::Array(Vec::new()),
            Some(run) => crate::services::mcp_dispatch::acp_server_entries_for(
                &mcp_caps,
                super::mcp::server_acp_servers(&self.servers, run),
            ),
            None => {
                let mcp_map = self.mcp_map();
                let servers = crate::services::mcp_dispatch::acp_server_entries_for(
                    &mcp_caps,
                    ensure_stdio_env(crate::services::mcp_dispatch::to_acp_servers(&mcp_map)),
                );
                super::mcp::host_only(&self.session_id, in_container, servers)
            }
        };

        // Resume a prior OpenCode session via `session/load` when we have its
        // id, falling back to `session/new` if the load fails (e.g. the
        // session was pruned). `session/load` replays history as
        // `session/update` notifications, which we intentionally drop here:
        // cold start runs before the per-turn update handler is wired and the
        // Fleet DB already holds the transcript.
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
                        tracing::warn!(target: "opencode", "session/load failed ({e}); starting fresh");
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
                Err(e) => tracing::warn!(target: "opencode", "set model failed: {e}"),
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
                target: "opencode",
                "model_override applied at session level via set_config_option, not per-message"
            );
        }

        let session_id = self.session_id.clone();
        let state_mu = self.state.clone();
        let aborted = self.aborted.clone();
        let msg_owned = msg.to_string();
        let system_prompt = self.system_prompt.clone();
        let needs_cold_start = state_mu.lock().await.is_none();
        let cold_starter = if needs_cold_start {
            Some(self.cold_start_fut(ctx.account_env.clone(), ctx.container_mount_credentials))
        } else {
            None
        };

        tokio::spawn(async move {
            if let Some(fut) = cold_starter {
                if let Err(e) = fut.await {
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "opencode",
                            &e.to_string(),
                            format!("OpenCode start-up failed: {e}"),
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
                                error: "OpenCode bridge: cold start did not initialise".into(),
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
                        "opencode".into()
                    } else {
                        model_label.clone()
                    },
                    tools_count: 0,
                })
                .await;

            // Surface OpenCode's live model list so the composer can render a
            // picker + round-trip a `model_switch` (Phase 2). Skip when empty.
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

            let content = super::prompt::acp_blocks(
                system_prompt.as_deref(),
                &msg_owned,
                super::prompt::Given::NotEmpty,
            );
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
                let _ = bridge_tx
                    .send(BridgeEvent::sign_in_or_error(
                        "opencode",
                        &e.to_string(),
                        format!("OpenCode prompt failed: {e}"),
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

    /// The MCP servers this bridge hands the agent, by name: the session's
    /// (user registry + Fleet's built-ins), none for a side question.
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
        OpenCodeBridge {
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
            system_prompt: self.system_prompt.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod container_tests {
    use crate::services::container::spawn::{agent_workdir, argv_for, SpawnRequest};
    use crate::services::exec_target::ExecTarget;

    fn target() -> ExecTarget {
        ExecTarget::Container {
            id: "c1".into(),
            workdir: "/srv/app".into(),
        }
    }

    #[test]
    fn opencode_container_argv_execs_the_in_container_binary_with_stdin() {
        let t = target();
        let argv = argv_for(&SpawnRequest {
            target: &t,
            provider_id: "opencode",
            host_program: r"C:\Users\me\AppData\Roaming\npm\opencode.cmd",
            args: &["acp".to_string()],
            envs: &[],
            cwd: "",
            pipe_stdin: true,
        })
        .unwrap();
        assert_eq!(argv[2], "-i", "ACP over stdin needs docker exec -i");
        let id_at = argv.iter().position(|a| a == "c1").unwrap();
        assert_eq!(argv[id_at + 1], "opencode");
        assert_eq!(argv[id_at + 2], "acp");
        assert!(!argv.iter().any(|a| a.ends_with(".cmd")));
    }

    /// Both session/new and session/load carry a cwd. Neither may be the
    /// host path.
    #[test]
    fn opencode_session_cwd_is_the_in_container_path() {
        assert_eq!(agent_workdir(&target(), r"C:\Users\me\proj"), "/srv/app");
    }
}
