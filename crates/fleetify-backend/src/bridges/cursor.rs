//! Cursor CLI bridge over the Agent Client Protocol (ACP).
//!
//! Drives `cursor-agent acp` (a JSON-RPC 2.0 / nd-JSON ACP server over stdio,
//! `cursor.com/docs/cli/acp`). Forked from the OpenCode bridge — Cursor's ACP
//! surface is near-identical, verified against a live `cursor-agent acp`
//! handshake (Cursor Agent `2026.05.28`, Windows). Notable points:
//!
//!   * **No `authenticate` call.** Cursor loads creds out-of-band from
//!     `cursor-agent login` (or `CURSOR_API_KEY`); `session/new` + `session/prompt`
//!     succeed without the advertised `cursor_login` ACP auth step. Don't add
//!     one: with expired tokens `authenticate(cursor_login)` opens a browser
//!     login and blocks until it finishes. Signed out, `session/new` answers
//!     `-32000`, which becomes the sign-in card.
//!   * **Runtime model selection** via `session/set_config_option`
//!     (`configId: "model"`) — `session/new` returns `models` +
//!     `configOptions` (model/mode) just like OpenCode; model ids are opaque
//!     `name[k=v,...]` strings (`default[]` = Auto) passed back verbatim.
//!   * **Modes** `agent`/`plan`/`ask` map from Fleetify's `permission_mode`.
//!   * **Blocking extension methods** `cursor/ask_question` + `cursor/create_plan`
//!     are answered over the shared [`AcpClient`]'s generic `on_request` hook;
//!     the chat router routes them to a renderer card (see `interactive.rs`).
//!
//! Binary resolution ([`resolve_cursor_bin`]) handles Cursor's off-PATH Windows
//! install (`%LOCALAPPDATA%\cursor-agent\cursor-agent.cmd`). The merged MCP map
//! attaches over ACP stdio; prior sessions resume via `session/load`.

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
use super::mcp::ensure_stdio_env;
use super::{BridgeContext, BridgeEvent};
use crate::providers::cli_auth::resolve_cursor_bin;

/// Seconds to wait for the ACP `initialize` response before declaring the
/// subprocess hung (parity with the Gemini bridge).
const INIT_TIMEOUT_SECS: u64 = 30;

/// Discover Cursor's model catalog WITHOUT starting a chat turn: spawn
/// `cursor-agent acp`, run the ACP handshake (no `authenticate`), open a
/// throwaway session, read its `availableModels`, and shut down. Used by the
/// `/agents/{id}/models` discovery endpoint to populate the picker before any
/// chat session has cold-started. The returned `ModelInfo.id` is the exact ACP
/// `modelId` the live session uses, so a model picked from this list applies
/// cleanly via `set_config_option` (unlike `cursor-agent models`, whose
/// simplified ids don't match the ACP `value`s). Requires the user to be
/// logged in — errors otherwise, which the caller treats as "no dynamic list"
/// and falls back to the static picker entries.
pub async fn list_models(project_path: &str) -> Result<Vec<ModelInfo>> {
    let bin = resolve_cursor_bin().ok_or_else(|| anyhow!("cursor-agent not found"))?;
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

    // A Windows `.cmd` shim too is spawned as itself: Rust runs it through
    // cmd.exe with the escaping a batch file needs (`spawn::argv_for`).
    let mut cmd = tokio_command(&bin);
    cmd.arg("acp");
    cmd.current_dir(&cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut proc =
        super::acp::spawn_agent(&mut cmd).map_err(|e| anyhow!("cursor-agent not found ({e})"))?;
    let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    if let Some(stderr) = proc.stderr.take() {
        super::stderr_tail::drain_lines(stderr, |_| {});
    }

    let client = Arc::new(AcpClient::new());
    client.attach(stdout, stdin).await?;
    let caps = json!({ "fs": { "readTextFile": false, "writeTextFile": false } });
    // Hang up whatever Cursor answers (signed out, it refuses the session),
    // then end its process tree: on Windows it runs as cmd → powershell →
    // node (see `end_process_tree`).
    let result = client
        .probe_session(
            caps,
            &cwd,
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        )
        .await;
    super::end_process_tree(&mut proc).await;
    let (_current, models) = parse_session_models(&result?);
    Ok(models)
}

/// Returns `true` when `mode` means "auto-allow all tool calls" for the Cursor
/// bridge — i.e. no permission dialog should be shown. Factored out so it can
/// be unit-tested independently of the async closure.
fn cursor_is_bypass(mode: &str) -> bool {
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
    /// ACP session id returned by `session/new`.
    acp_session_id: String,
    /// Currently-applied model id (after any `set_config_option`).
    current_model_id: String,
    /// Models OpenCode offered for this session — surfaced to the renderer
    /// for the live model picker (Phase 2).
    available_models: Vec<ModelInfo>,
}

pub struct CursorBridge {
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
    /// the mode is not a bypass mode, Cursor's `session/request_permission`
    /// routes through here to the renderer's dialog.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Handler for Cursor's blocking `cursor/ask_question` extension request.
    /// Wired by the chat router to a renderer round-trip; when absent the
    /// bridge auto-answers `skipped` so the agent never stalls.
    pub ask_question_handler: Option<super::acp::RequestHandler>,
    /// Handler for Cursor's blocking `cursor/create_plan` extension request.
    /// When absent the bridge auto-answers `accepted`.
    pub create_plan_handler: Option<super::acp::RequestHandler>,
    /// Per-tool allow/deny overlay from `session.tool_overrides`. Keys and
    /// values are lowercased. Empty (the default) means no overrides apply.
    pub tool_overrides: std::collections::HashMap<String, String>,
    aborted: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

impl CursorBridge {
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
            servers: Vec::new(),
            resume_session_id: None,
            permission_handler: None,
            ask_question_handler: None,
            create_plan_handler: None,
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

    /// Wire the renderer round-trip handlers for Cursor's blocking extension
    /// methods (`cursor/ask_question`, `cursor/create_plan`). Either may be
    /// `None` (the bridge then auto-answers skipped/accepted).
    pub fn with_cursor_request_handlers(
        mut self,
        ask_question: Option<super::acp::RequestHandler>,
        create_plan: Option<super::acp::RequestHandler>,
    ) -> Self {
        self.ask_question_handler = ask_question;
        self.create_plan_handler = create_plan;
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
            .ok_or_else(|| anyhow!("Cursor session not started"))?;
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

    /// Lazily spawn `cursor-agent acp`, run the ACP handshake (no
    /// `authenticate`), create the session, and apply model / mode. Idempotent.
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
            "cursor-cli",
            mount_credentials,
        )
        .await?;

        let (mut cmd, in_container, told_cwd) = match &place {
            // On a server: the binary the turn's check found, in the run's
            // folder, with nothing of this machine's account.
            super::spawn::Place::Server { run, program } => (
                super::spawn::server_command(
                    &self.session_id,
                    run,
                    program,
                    &["acp".to_string()],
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
                let bin = resolve_cursor_bin().unwrap_or_else(|| "cursor-agent".to_string());
                // Multi-account isolation (no-op for the System account).
                // Host-only: the HOME/XDG overrides name host paths.
                let mut envs: Vec<(String, String)> = if *in_container {
                    Vec::new()
                } else {
                    account_env.clone()
                };
                // Credentials that crossed the boundary (Tier A). Empty on
                // the host.
                envs.extend(preflight.envs.iter().cloned());

                // The Windows `.cmd` shim wrapping lives in the spawn
                // helper's host branch now — it is a host-only concern, and
                // building it here is how `cmd /C` used to leak into a Linux
                // container's argv. Inside, the binary is plain `agent` on
                // PATH (see the container provider table).
                let mut args = vec!["acp".to_string()];
                args.extend(preflight.args.iter().cloned());

                let cmd = crate::services::container::spawn::command(
                    &crate::services::container::spawn::SpawnRequest {
                        target,
                        provider_id: "cursor-cli",
                        host_program: &bin,
                        args: &args,
                        envs: &envs,
                        cwd: &cwd,
                        pipe_stdin: true,
                    },
                )?;
                // The cwd cursor is TOLD about, which is not the one docker
                // got. `-w` already put the process inside; session/new and
                // session/load name the directory a second time over the
                // protocol, and the host path does not exist on cursor's
                // side of the boundary.
                let told = crate::services::container::spawn::agent_workdir(target, &cwd);
                (cmd, *in_container, told)
            }
        };

        let on_server = place.server().is_some();
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            if on_server {
                anyhow!("Couldn't start Cursor CLI on the server ({e}).")
            } else {
                anyhow!(
                    "Cursor CLI not found ({e}). Install: curl https://cursor.com/install -fsS | bash"
                )
            }
        })?;

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for cursor-agent acp"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for cursor-agent acp"))?;
        if let Some(stderr) = proc.stderr.take() {
            super::stderr_tail::drain_lines(stderr, |line| {
                tracing::debug!(target: "cursor.stderr", "{line}");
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
                let bypass = cursor_is_bypass(perm_mode.as_str());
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
                            target: "cursor.permission",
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

        // Cursor's blocking extension methods. If the chat router wired a
        // renderer round-trip handler use it; otherwise auto-answer so the
        // agent never stalls waiting on a reply (skipped question / accepted
        // plan). The notification-only methods are dropped (no-op).
        let ask = self.ask_question_handler.clone().unwrap_or_else(|| {
            Arc::new(|_p: Value| {
                Box::pin(async move { Ok(json!({ "outcome": { "outcome": "skipped" } })) })
            })
        });
        client.on_request("cursor/ask_question", ask).await;
        let plan = self.create_plan_handler.clone().unwrap_or_else(|| {
            Arc::new(|_p: Value| {
                Box::pin(async move { Ok(json!({ "outcome": { "outcome": "accepted" } })) })
            })
        });
        client.on_request("cursor/create_plan", plan).await;

        // Handshake. Cursor needs NO `authenticate` — `session/new` works with
        // creds cached by `cursor-agent login` / CURSOR_API_KEY (verified).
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
            anyhow!("Cursor timed out after {INIT_TIMEOUT_SECS}s. Check that `cursor-agent acp` runs locally.")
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
        super::mcp::require_http_mcp("Cursor CLI", !self.servers.is_empty(), &mcp_caps)?;
        let mcp_servers = match place.server() {
            Some(run) => crate::services::mcp_dispatch::acp_server_entries_for(
                &mcp_caps,
                super::mcp::server_acp_servers(&self.servers, run),
            ),
            None => {
                let mcp_map = crate::services::mcp_dispatch::build_session_map(
                    &self.session_id,
                    self.is_staff,
                    self.agent_template.as_deref(),
                    &self.servers,
                );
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
                        tracing::warn!(target: "cursor", "session/load failed ({e}); starting fresh");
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
                Err(e) => tracing::warn!(target: "cursor", "set model failed: {e}"),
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
                target: "cursor",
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
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "cursor-cli",
                            &e.to_string(),
                            format!("Cursor start-up failed: {e}"),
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
                                error: "Cursor bridge: cold start did not initialise".into(),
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
                        "cursor".into()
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
                let _ = bridge_tx
                    .send(BridgeEvent::sign_in_or_error(
                        "cursor-cli",
                        &e.to_string(),
                        format!("Cursor prompt failed: {e}"),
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

    fn cold_start_fut(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let bridge = CursorBridge {
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            effort: self.effort.clone(),
            is_staff: self.is_staff,
            agent_template: self.agent_template.clone(),
            servers: self.servers.clone(),
            resume_session_id: self.resume_session_id.clone(),
            permission_handler: self.permission_handler.clone(),
            ask_question_handler: self.ask_question_handler.clone(),
            create_plan_handler: self.create_plan_handler.clone(),
            tool_overrides: self.tool_overrides.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
        };
        Box::pin(async move { bridge.cold_start(account_env, mount_credentials).await })
    }
}

#[cfg(test)]
mod tests;
