//! Kimi (Moonshot) Code CLI bridge over the Agent Client Protocol (ACP).
//!
//! Kimi Code CLI ships a first-class ACP server: `kimi acp` speaks JSON-RPC
//! over stdin/stdout (the same protocol OpenCode / Hermes / Grok Build
//! use), so this is an opencode.rs-style clone — spawn `kimi acp`, run the ACP
//! handshake + `session/new`, then forward `session/update` notifications as
//! the `BridgeEvent`s the renderer already understands.
//!
//! Differences from the OpenCode bridge (Kimi's CLI is intentionally lean):
//!   * **Spawn:** plain `kimi acp` — there are no documented `--model` /
//!     `--approval-mode` flags for ACP mode, so model + approval ride through
//!     ACP (`session/new` model defaults; permissions via
//!     `session/request_permission`) rather than process args.
//!   * **Auth:** Kimi authenticates out-of-band — you run `kimi` once and
//!     send `/login`. So we only call ACP `authenticate` when `initialize`
//!     actually advertises an `authMethods` entry; otherwise we go straight
//!     to `session/new`. A "not logged in" error surfaces verbatim.
//!
//! MCP servers (user registry + fleet built-ins) attach over ACP
//! `session/new` via `ensure_stdio_env(to_acp_servers(..))` — identical to
//! every other ACP bridge.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

use super::acp::forks::{extract_tool_output, translate_acp_tool_call};
use super::acp::AcpClient;
use super::mcp::ensure_stdio_env;
use super::BridgeEvent;
use crate::services::cli_sessions::spawned::SpawnedPid;

/// Seconds to wait for the ACP `initialize` response. If the handshake
/// doesn't complete in this window the subprocess has hung — bail out.
const INIT_TIMEOUT_SECS: u64 = 30;

/// Returns `true` when `mode` means "auto-allow all tool calls" for the Kimi
/// bridge — i.e. no permission dialog should be shown. Factored out so it can
/// be unit-tested independently of the async closure.
fn kimi_is_bypass(mode: &str) -> bool {
    matches!(mode, "bypassPermissions" | "dontAsk" | "yolo")
}

/// Compose the ACP `session/prompt` content for one turn. ACP `session/new`
/// carries no system-prompt slot, so a present system prompt (the staff
/// session's Fleet prompt, or an agent template) rides
/// in as a leading text block ahead of the user's text. Additive — it layers
/// onto Kimi's built-in tool-use prompt. An absent/empty prompt yields a
/// single user-text block.
fn compose_prompt_content(system_prompt: Option<&str>, msg: &str) -> Value {
    super::prompt::acp_blocks(system_prompt, msg, super::prompt::Given::NotEmpty)
}

// ── Bridge state (Arc'd so handlers can hold a reference) ────────
struct State {
    client: Arc<AcpClient>,
    /// Process handle kept alive for the session; dropped on shutdown.
    _proc: Child,
    /// `_proc` registered as Fleetify's own while the state lives, so the
    /// sessions listing never takes this session for one open in a
    /// terminal (`cli_sessions::kimi`).
    _own_process: SpawnedPid,
    /// ACP session id returned by session/new.
    acp_session_id: String,
    /// Model label (best-effort — Kimi doesn't surface it in init).
    model_label: String,
}

pub struct KimiBridge {
    pub session_id: String,
    pub project_path: String,
    pub permission_mode: String,
    pub model_name: Option<String>,
    /// Staff orchestrator prompt or an agent-template prompt, set by the chat
    /// router exactly as for the other ACP bridges. ACP has no system-prompt
    /// slot, so it rides in as a leading text block on the turn.
    pub system_prompt: Option<String>,
    pub is_staff: bool,
    pub agent_template: Option<String>,
    /// No MCP servers at all, not even Fleet's built-ins: a side question's
    /// read-only turn. Off for every other turn.
    pub no_mcp: bool,
    /// The MCP entries of the servers attached to the session
    /// ([`ServerEntry`](crate::services::mcp_dispatch::ServerEntry)): none
    /// for staff or a container turn.
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,
    /// Live tool-permission callback. When set AND the ACP approval mode is
    /// `"default"`, the ACP client's `on_permission_request` routes through
    /// this handler (the renderer's permission dialog). Unset → auto-deny.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Per-tool allow/deny overlay from `session.tool_overrides`. Keys and
    /// values are lowercased. Empty (the default) means no overrides apply.
    pub tool_overrides: std::collections::HashMap<String, String>,
    aborted: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

impl KimiBridge {
    pub fn new(
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        permission_mode: impl Into<String>,
        model_name: Option<String>,
        is_staff: bool,
        agent_template: Option<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            permission_mode: permission_mode.into(),
            model_name,
            system_prompt: None,
            is_staff,
            agent_template,
            no_mcp: false,
            servers: Vec::new(),
            permission_handler: None,
            tool_overrides: std::collections::HashMap::new(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(None)),
        }
    }

    /// Builder hook for the chat router to inject the live permission
    /// callback. Same shape as `OpenCodeBridge::with_permission_handler`.
    pub fn with_permission_handler(
        mut self,
        handler: super::permission::PermissionHandler,
    ) -> Self {
        self.permission_handler = Some(handler);
        self
    }

    /// Lazily spawn `kimi acp`, run the ACP handshake, and create the ACP
    /// session. Idempotent — first call sets up State, later calls return.
    async fn cold_start(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        // Strip any `\\?\` verbatim prefix before handing the cwd to kimi —
        // some ACP agents choke on it. New session rows are normalized at
        // create time, but pre-existing rows could still carry it.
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
            "kimi-code",
            mount_credentials,
        )
        .await?;

        let (mut cmd, in_container, agent_cwd) = match &place {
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
                let bin = which::which("kimi")
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| "kimi".to_string());
                // Multi-account isolation (no-op for the System account).
                // Host-only: the HOME/XDG overrides are host paths, and the
                // container has its own home — forwarding them points kimi
                // at nothing.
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
                        provider_id: "kimi-code",
                        host_program: &bin,
                        args: &args,
                        envs: &envs,
                        cwd: &cwd,
                        // ACP is a long-lived JSON-RPC conversation over
                        // stdin; `docker exec -i` carries it only because
                        // this is on.
                        pipe_stdin: true,
                    },
                )?;
                // The cwd kimi is TOLD about, which is not the one docker
                // got. `-w` already put the process inside; `session/new`
                // names the directory a second time over the protocol, and
                // the host path does not exist on kimi's side of the
                // boundary.
                let told = crate::services::container::spawn::agent_workdir(target, &cwd);
                (cmd, *in_container, told)
            }
        };

        let on_server = place.server().is_some();
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            if on_server {
                anyhow!("Couldn't start Kimi Code on the server ({e}).")
            } else {
                anyhow!(
                    "Kimi Code CLI not found ({e}). Install it (see \
                     https://moonshotai.github.io/kimi-cli), then run `kimi` and `/login` to authenticate."
                )
            }
        })?;
        // kimi writes a presence marker for the session this process opens:
        // the sessions listing leaves it out by this process.
        let own_process = SpawnedPid::register(proc.id());

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for kimi acp"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for kimi acp"))?;

        // Drain stderr so MCP-server startup failures don't backpressure the
        // subprocess.
        if let Some(stderr) = proc.stderr.take() {
            super::stderr_tail::drain_lines(stderr, |line| {
                tracing::debug!(target: "kimi.stderr", "{line}");
            });
        }

        let client = Arc::new(AcpClient::new());
        client.attach(stdout, stdin).await?;

        // Permission handler routing — same three-way split as the OpenCode
        // bridge: bypass → auto-allow; handler set → ask the user; neither →
        // auto-deny stub (safe fallback).
        // Per-tool overrides (tool_overrides) are consulted FIRST and
        // short-circuit the mode/handler logic when present.
        let perm_mode = self.permission_mode.clone();
        let perm_handler = self.permission_handler.clone();
        let overrides = self.tool_overrides.clone();
        client
            .on_permission_request(Arc::new(move |params| {
                let bypass = kimi_is_bypass(perm_mode.as_str());
                let handler = perm_handler.clone();
                let overrides = overrides.clone();
                Box::pin(async move {
                    // Extract tool name before bypass/handler check so the override
                    // can short-circuit regardless of mode.
                    let tool_name = params
                        .get("toolCall")
                        .and_then(|tc| tc.get("name"))
                        .or_else(|| params.get("tool_name"))
                        .or_else(|| params.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    // Per-tool override takes priority over mode logic. It
                    // matches the request's kind, not the agent's title.
                    if let Some(forced) =
                        super::acp_override_decision(&overrides, params.get("toolCall"))
                    {
                        let option_id = if forced { "allow_once" } else { "deny" };
                        return Ok(json!({
                            "outcome": { "outcome": "selected", "optionId": option_id }
                        }));
                    }
                    if bypass {
                        return Ok(json!({
                            "outcome": { "outcome": "selected", "optionId": "allow_once" }
                        }));
                    }
                    if let Some(h) = handler {
                        let approved = h(tool_name, params.clone()).await;
                        let option_id = if approved { "allow_once" } else { "deny" };
                        return Ok(json!({
                            "outcome": { "outcome": "selected", "optionId": option_id }
                        }));
                    }
                    tracing::warn!(
                        target: "kimi.permission",
                        "auto-denied ACP permission request — no permission_handler wired"
                    );
                    Ok(json!({
                        "outcome": { "outcome": "selected", "optionId": "deny" }
                    }))
                })
            }))
            .await;

        // fs read / write: scope to project_path. Outside-project paths are
        // refused with -32000. None on a server, whose files aren't here
        // (the agent uses its own tools there).
        let project = place.fs_root(&self.project_path).to_string();
        let project_for_read = project.clone();
        client
            .on_fs_read(Arc::new(move |params: Value| {
                let project = project_for_read.clone();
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

        let project_for_write = project.clone();
        client
            .on_fs_write(Arc::new(move |params: Value| {
                let project = project_for_write.clone();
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

        // ACP handshake.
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
            anyhow!(
                "Kimi timed out starting up after {INIT_TIMEOUT_SECS}s. Try again, or check that `kimi acp` runs locally (and that you've run `kimi` → `/login`)."
            )
        })??;

        // Kimi authenticates out-of-band (`kimi` → `/login`). Only call ACP
        // `authenticate` when `initialize` actually advertises a method;
        // otherwise go straight to session/new. A genuine auth failure here
        // surfaces verbatim so the user knows to log in.
        if let Some(method_id) = init
            .get("authMethods")
            .and_then(|v| v.as_array())
            .and_then(|methods| methods.first())
            .and_then(|m| m.get("id"))
            .and_then(|v| v.as_str())
        {
            client.authenticate(method_id).await.map_err(|e| {
                anyhow!("Kimi authentication failed ({e}). Run `kimi` in a terminal and `/login` first.")
            })?;
        }

        // Materialize merged MCP map (user registry + fleet built-ins) for ACP
        // session/new — same wiring as the OpenCode / Hermes / Grok bridges.
        // The attached servers' entries go only to an agent that advertises
        // http MCP in `initialize`; with servers attached and none, the turn
        // fails saying so. On a server: only the attached servers, through
        // the tunnel.
        let mcp_caps = crate::services::mcp_dispatch::acp_mcp_caps(&init);
        super::mcp::require_http_mcp(
            "Kimi Code",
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
                tracing::info!(
                    target: "kimi",
                    session_id = %self.session_id,
                    is_staff = self.is_staff,
                    agent_template = self.agent_template.as_deref().unwrap_or(""),
                    mcp_mounted = ?mcp_map.keys().collect::<Vec<_>>(),
                    "kimi MCP servers built"
                );
                super::mcp::host_only(&self.session_id, in_container, servers)
            }
        };
        let acp_session_id = client
            .session_new(&agent_cwd, mcp_servers)
            .await
            .map_err(|e| {
                anyhow!(
                "session/new failed: {e}. If this is an auth error, run `kimi` → `/login` first."
            )
            })?;

        let model_label = self
            .model_name
            .clone()
            .unwrap_or_else(|| "kimi".to_string());

        *guard = Some(State {
            client,
            _proc: proc,
            _own_process: own_process,
            acp_session_id,
            model_label,
        });
        Ok(())
    }

    pub async fn send_message(
        &self,
        msg: &str,
        ctx: super::BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        self.aborted.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<BridgeEvent>(32);
        let bridge_tx = tx.clone();

        // Model / base_url / header overrides don't apply at runtime for an
        // ACP subprocess (the session is already created, and `kimi acp`
        // exposes no model flag). Documented Day-1 limit — parity with OpenCode.
        if ctx.model_override.is_some() {
            tracing::warn!(
                target: "kimi",
                "Kimi bridge: model_override not supported at runtime (ACP session already created). Ignoring."
            );
        }
        if !ctx.extra_headers.is_empty() {
            tracing::warn!(
                target: "kimi",
                "kimi bridge: extra_headers from active proxy are ignored on a CLI subprocess."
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
                            "kimi-code",
                            &e.to_string(),
                            format!("Kimi start-up failed: {e}"),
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

            let (client, acp_sid, model_label) = {
                let g = state_mu.lock().await;
                match g.as_ref() {
                    Some(s) => (
                        s.client.clone(),
                        s.acp_session_id.clone(),
                        s.model_label.clone(),
                    ),
                    None => {
                        let _ = bridge_tx
                            .send(BridgeEvent::Error {
                                error: "Kimi bridge: cold start did not initialise".into(),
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
                    model: model_label.clone(),
                    tools_count: 0,
                })
                .await;

            let usage_acc = Arc::new(Mutex::new(UsageAcc::default()));

            let event_tx = bridge_tx.clone();
            let acc_clone = usage_acc.clone();
            let aborted_handler = aborted.clone();
            client
                .on_session_update(Arc::new(move |params: Value| {
                    let event_tx = event_tx.clone();
                    let acc = acc_clone.clone();
                    let aborted = aborted_handler.clone();
                    Box::pin(async move {
                        translate_session_update(params, &event_tx, &acc, &aborted).await;
                    })
                }))
                .await;

            let content = compose_prompt_content(system_prompt.as_deref(), &msg_owned);
            let prompt_res = client.session_prompt(&acp_sid, content).await;

            if let Ok(result) = &prompt_res {
                fold_usage_from_prompt_result(result, &usage_acc).await;
            }

            let final_usage = usage_acc.lock().await.clone();
            if final_usage.has_any() {
                let cost_usd = crate::services::pricing::calculate_cost(
                    &model_label,
                    final_usage.input_tokens as i64,
                    final_usage.output_tokens as i64,
                    final_usage.cache_read_tokens as i64,
                    final_usage.cache_write_tokens as i64,
                );
                let _ = bridge_tx
                    .send(BridgeEvent::Cost {
                        usage: final_usage.to_json(),
                        cost_usd,
                        model: model_label.clone(),
                    })
                    .await;
            }

            // A stopped turn's stream closes under it (on a server, Stop ends
            // the run's ssh): that is the stop, not a failure to show.
            if let (Err(e), false) = (&prompt_res, aborted.load(Ordering::SeqCst)) {
                let _ = bridge_tx
                    .send(BridgeEvent::sign_in_or_error(
                        "kimi-code",
                        &e.to_string(),
                        format!("Kimi prompt failed: {e}"),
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

    /// Cancel the in-flight prompt. Best-effort — ACP `session/cancel` is a
    /// notification, so tail events flush naturally as `Status: done`.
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

    /// The bridge a cold start runs on: this one's session and settings, with
    /// an abort flag of its own.
    pub(crate) fn cold_start_copy(&self) -> Self {
        KimiBridge {
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            system_prompt: self.system_prompt.clone(),
            is_staff: self.is_staff,
            agent_template: self.agent_template.clone(),
            no_mcp: self.no_mcp,
            servers: self.servers.clone(),
            permission_handler: self.permission_handler.clone(),
            tool_overrides: self.tool_overrides.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
        }
    }

    // Wraps cold_start in a 'static future so the spawned turn task can drive
    // it without holding the bridge ref.
    fn cold_start_fut(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let bridge = self.cold_start_copy();
        Box::pin(async move { bridge.cold_start(account_env, mount_credentials).await })
    }
}

// ── session/update → BridgeEvent translation ─────────────────────
#[derive(Clone, Default, Debug)]
struct UsageAcc {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
}
impl UsageAcc {
    fn has_any(&self) -> bool {
        self.input_tokens + self.output_tokens + self.cache_read_tokens + self.cache_write_tokens
            > 0
    }
    fn to_json(&self) -> Value {
        json!({
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "cache_read_tokens": self.cache_read_tokens,
            "cache_write_tokens": self.cache_write_tokens,
        })
    }
}

async fn translate_session_update(
    params: Value,
    tx: &mpsc::Sender<BridgeEvent>,
    usage_acc: &Arc<Mutex<UsageAcc>>,
    aborted: &Arc<AtomicBool>,
) {
    if aborted.load(Ordering::SeqCst) {
        return;
    }
    let update = params.get("update").cloned().unwrap_or(Value::Null);
    let kind = update
        .get("sessionUpdate")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    match kind {
        "agent_message_chunk" => {
            let content = update.get("content").cloned().unwrap_or(Value::Null);
            let text = content.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let is_thought = content
                .get("annotations")
                .and_then(|a| a.get("thought"))
                .and_then(|t| t.as_bool())
                .unwrap_or(false);
            if !text.is_empty() {
                if is_thought {
                    let _ = tx
                        .send(BridgeEvent::Thinking {
                            text: text.to_string(),
                        })
                        .await;
                } else {
                    let _ = tx
                        .send(BridgeEvent::MessageDelta {
                            text: text.to_string(),
                        })
                        .await;
                }
            }
        }
        "agent_thought_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !text.is_empty() {
                let _ = tx
                    .send(BridgeEvent::Thinking {
                        text: text.to_string(),
                    })
                    .await;
            }
        }
        "tool_call" => {
            let (name, input) = translate_acp_tool_call(&update);
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let _ = tx
                .send(BridgeEvent::ToolStart {
                    tool_id,
                    name,
                    input,
                })
                .await;
        }
        "tool_call_update" => {
            let status = update
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let mut input_patch = serde_json::Map::new();
            if update.get("rawInput").is_some() || update.get("locations").is_some() {
                let (_, translated) = translate_acp_tool_call(&update);
                if let Some(obj) = translated.as_object() {
                    for (k, v) in obj {
                        input_patch.insert(k.clone(), v.clone());
                    }
                }
            }
            if let Some(content) = update.get("content").and_then(|v| v.as_array()) {
                for block in content {
                    let bt = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if bt == "diff" {
                        if let Some(old) = block.get("oldText").and_then(|v| v.as_str()) {
                            input_patch.insert("old_string".into(), Value::String(old.to_string()));
                        }
                        if let Some(new) = block.get("newText").and_then(|v| v.as_str()) {
                            input_patch.insert("new_string".into(), Value::String(new.to_string()));
                        }
                        if !input_patch.contains_key("file_path") {
                            if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                                input_patch
                                    .insert("file_path".into(), Value::String(p.to_string()));
                            }
                        }
                    }
                }
            }
            if !input_patch.is_empty() {
                let _ = tx
                    .send(BridgeEvent::ToolUpdate {
                        tool_id: tool_id.clone(),
                        input: Value::Object(input_patch),
                    })
                    .await;
            }
            if status == "completed" || status == "failed" {
                let output = extract_tool_output(update.get("content").unwrap_or(&Value::Null));
                let _ = tx
                    .send(BridgeEvent::ToolEnd {
                        tool_id,
                        output,
                        is_error: status == "failed",
                    })
                    .await;
            }
        }
        "usage" => {
            let mut acc = usage_acc.lock().await;
            acc.input_tokens += update
                .get("input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            acc.output_tokens += update
                .get("output_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            acc.cache_read_tokens += update
                .get("cached_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
        }
        _ => {}
    }
}

async fn fold_usage_from_prompt_result(result: &Value, acc: &Arc<Mutex<UsageAcc>>) {
    // Usage may ride on the response itself or under `usage`. Probe both.
    let candidates: Vec<&Value> = vec![result, result.get("usage").unwrap_or(&Value::Null)];
    let mut g = acc.lock().await;
    for src in candidates {
        if let Value::Object(_) = src {
            if let Some(v) = src.get("input_tokens").and_then(|v| v.as_u64()) {
                g.input_tokens += v;
            }
            if let Some(v) = src.get("output_tokens").and_then(|v| v.as_u64()) {
                g.output_tokens += v;
            }
            if let Some(v) = src.get("cached_tokens").and_then(|v| v.as_u64()) {
                g.cache_read_tokens += v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kimi_is_bypass_native_yolo_auto_allows() {
        // Kimi's native "yolo" maps to the bypass tier — same as
        // bypassPermissions.
        assert!(kimi_is_bypass("yolo"));
        assert_eq!(kimi_is_bypass("yolo"), kimi_is_bypass("bypassPermissions"));
        // Canonical bypass modes still work.
        assert!(kimi_is_bypass("bypassPermissions"));
        assert!(kimi_is_bypass("dontAsk"));
        // Ask-like modes must NOT bypass.
        assert!(!kimi_is_bypass("default"));
        assert!(!kimi_is_bypass("plan"));
        assert!(!kimi_is_bypass("ask"));
    }

    #[test]
    fn ensure_stdio_env_backfills_only_envless_stdio() {
        let input = json!([
            { "name": "a", "command": "node", "args": ["x"] },
            { "name": "b", "command": "node", "args": [], "env": [{"name":"K","value":"v"}] },
            { "name": "c", "type": "http", "url": "http://x", "headers": [] },
        ]);
        let out = ensure_stdio_env(input);
        let arr = out.as_array().unwrap();
        assert_eq!(arr[0]["env"], json!([])); // injected
        assert_eq!(arr[1]["env"], json!([{"name":"K","value":"v"}])); // preserved
        assert!(arr[2].get("env").is_none()); // http untouched
        assert_eq!(ensure_stdio_env(json!({})), json!({})); // non-array passthrough
    }

    #[test]
    fn compose_prompt_content_prepends_then_passes_through() {
        let c = compose_prompt_content(Some("You ARE Fleet"), "list agents");
        let arr = c.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["text"], "You ARE Fleet");
        assert_eq!(arr[1]["text"], "list agents");
        for sp in [None, Some("")] {
            let c = compose_prompt_content(sp, "hello");
            assert_eq!(c.as_array().unwrap().len(), 1);
            assert_eq!(c.as_array().unwrap()[0]["text"], "hello");
        }
    }

    #[test]
    fn translate_acp_tool_call_maps_kinds() {
        assert_eq!(
            translate_acp_tool_call(&json!({ "kind": "read", "rawInput": { "file_path": "/x" } }))
                .0,
            "Read"
        );
        assert_eq!(
            translate_acp_tool_call(&json!({ "kind": "execute" })).0,
            "Bash"
        );
        // locations[0].path lifts into file_path when rawInput is empty.
        let (_, i) =
            translate_acp_tool_call(&json!({ "kind": "read", "locations": [{ "path": "/y" }] }));
        assert_eq!(i["file_path"], "/y");
    }

    #[test]
    fn extract_tool_output_concatenates_blocks() {
        let v = json!([
            { "type": "text", "text": "first" },
            { "type": "content", "content": { "text": "second" } },
            { "type": "diff", "path": "src/x.rs" },
        ]);
        let s = extract_tool_output(&v);
        assert!(s.contains("first") && s.contains("second") && s.contains("[diff: src/x.rs]"));
    }
}

#[cfg(test)]
mod container_tests {
    use crate::services::container::spawn::{agent_workdir, argv_for, SpawnRequest};
    use crate::services::exec_target::ExecTarget;

    fn target() -> ExecTarget {
        ExecTarget::Container {
            id: "c1".into(),
            workdir: "/work".into(),
        }
    }

    /// `kimi acp` is a long-lived JSON-RPC conversation over stdin. Without
    /// `docker exec -i` the agent starts and then hangs on its first read.
    #[test]
    fn kimi_container_argv_execs_the_in_container_binary_with_stdin() {
        let t = target();
        let argv = argv_for(&SpawnRequest {
            target: &t,
            provider_id: "kimi-code",
            host_program: r"C:\Users\me\AppData\Roaming\npm\kimi.cmd",
            args: &["acp".to_string()],
            envs: &[],
            cwd: "",
            pipe_stdin: true,
        })
        .unwrap();
        assert_eq!(argv[2], "-i", "ACP over stdin needs docker exec -i");
        let id_at = argv.iter().position(|a| a == "c1").unwrap();
        assert_eq!(argv[id_at + 1], "kimi");
        assert_eq!(argv[id_at + 2], "acp");
        assert!(
            !argv.iter().any(|a| a.ends_with(".cmd")),
            "the host shim must not leak into the container argv: {argv:?}"
        );
    }

    /// session/new names the directory a second time, over the protocol. The
    /// host path does not exist on kimi's side.
    #[test]
    fn kimi_session_new_cwd_is_the_in_container_path() {
        assert_eq!(agent_workdir(&target(), r"C:\Users\me\proj"), "/work");
    }
}
