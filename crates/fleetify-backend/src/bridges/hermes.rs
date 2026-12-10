//! Hermes agent bridge over the Agent Client Protocol (ACP).
//!
//! Drives `hermes acp` (a JSON-RPC 2.0 / nd-JSON ACP server over stdio).
//! Forked from the OpenCode bridge — same `AcpClient` transport, but Hermes
//! switches models via `session/set_model`, modes via `session/set_mode`
//! (`default`/`accept_edits`/`dont_ask`), and prepends a system prompt as a
//! leading text block when one is present (Hermes has no ACP system-prompt slot).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use fleetify_core::process::tokio_command;
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

pub use super::acp::forks::{models_to_json, ModelInfo};
use super::acp::forks::{
    parse_session_models, pick_permission_option, tokens_from_prompt_result,
    translate_session_update,
};
use super::acp::AcpClient;
use super::mcp::ensure_stdio_env;
use super::{BridgeContext, BridgeEvent};
use crate::providers::cli_auth::resolve_hermes_bin;

/// Seconds to wait for the ACP `initialize` response before declaring the
/// subprocess hung (parity with the Gemini bridge).
const INIT_TIMEOUT_SECS: u64 = 30;

/// Discover the models Hermes offers WITHOUT starting a full chat — backs the
/// toolbar's `GET /agents/hermes/models` so the picker shows Hermes' real
/// per-provider list before any session has cold-started (parity with the
/// OpenCode probe). Hermes only reports its model list in the `session/new`
/// result (`_build_model_state` → curated models for the active provider), so
/// we spawn a transient `hermes acp`, run the handshake, read the list out of a
/// throwaway `session/new`, then drop the process. Both calls are timeout-
/// bounded because Hermes' boot is heavy (loads skills + model caches).
///
/// Returns `Err` when Hermes isn't installed; an `Ok(vec![])` when Hermes has
/// no working provider (its `session/new` fails with "No LLM provider
/// configured"). The caller maps both to an empty list → the renderer keeps its
/// static `"Hermes (configured model)"` fallback.
pub async fn list_models(project_path: &str) -> Result<Vec<ModelInfo>> {
    let bin = resolve_hermes_bin().ok_or_else(|| anyhow!("hermes not found"))?;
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
    cmd.args(hermes_acp_args())
        .current_dir(&cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut proc =
        super::acp::spawn_agent(&mut cmd).map_err(|e| anyhow!("hermes not found ({e})"))?;
    let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    if let Some(stderr) = proc.stderr.take() {
        super::stderr_tail::drain_lines(stderr, |_| {});
    }

    let client = Arc::new(AcpClient::new());
    client.attach(stdout, stdin).await?;
    // Discovery runs no tools, so advertise no fs capability.
    let caps = json!({ "fs": { "readTextFile": false, "writeTextFile": false } });
    tokio::time::timeout(
        std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        client.initialize(caps),
    )
    .await
    .map_err(|_| anyhow!("hermes timed out during model discovery"))??;
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        client.call("session/new", json!({ "cwd": cwd, "mcpServers": [] })),
    )
    .await
    .map_err(|_| anyhow!("hermes timed out creating discovery session"))??;
    let (_current, models) = parse_session_models(&resp);
    client.shutdown().await;
    // `proc` drops here → the transient ACP server is killed.
    Ok(models)
}

/// Emits `{models: [{id, name}], current}` for authenticated providers only,
/// ids `provider:model`. `current` is the configured provider+model
/// (`ctx.current_provider`/`ctx.current_model`, surfaced as `p["provider"]` /
/// `p["model"]`) encoded the same way — but ONLY when it's actually in the
/// emitted list, so the renderer never heals a session to a model the picker
/// can't show. (Python must sit at column 0 — passed verbatim to `python -c`.)
const INVENTORY_SCRIPT: &str = r#"import json
from hermes_cli.inventory import load_picker_context, build_models_payload
ctx = load_picker_context()
p = build_models_payload(ctx, include_unconfigured=False, picker_hints=True, max_models=50)
out = []
for r in p.get("providers", []):
    if not r.get("authenticated"):
        continue
    slug = r.get("slug")
    if not slug:
        continue
    for m in (r.get("models") or []):
        if isinstance(m, str) and m:
            out.append({"id": slug + ":" + m, "name": m})
ids = {o["id"] for o in out}
current = None
cp, cm = p.get("provider"), p.get("model")
if cp and cm:
    cand = str(cp) + ":" + str(cm)
    if cand in ids:
        current = cand
print(json.dumps({"models": out, "current": current}))
"#;

/// The command that runs [`INVENTORY_SCRIPT`] under Hermes' Python `py`, in
/// `cwd`.
///
/// `-I` is Python's isolated mode: the folder it runs in doesn't go first on
/// `sys.path`, as it does for `-c`, so no module comes from there, and
/// `PYTHON*` variables and the user's site-packages are ignored. Hermes runs
/// from its own environment, which uses neither.
fn inventory_command(py: &std::path::Path, cwd: &std::path::Path) -> tokio::process::Command {
    let mut cmd = tokio_command(py);
    cmd.args(["-I", "-c"])
        .arg(INVENTORY_SCRIPT)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    cmd
}

/// Discover the models for **every authenticated provider** Hermes can use
/// (not just the currently-selected one), so the picker can offer a provider
/// selector. Unlike [`list_models`] (a live `session/new` probe that only
/// reports the active provider's catalog), this reads Hermes' own picker
/// inventory — `hermes_cli.inventory.build_models_payload` — via the venv
/// Python, the same source the `hermes model` picker and dashboard
/// `/api/model/options` use. Returns one [`ModelInfo`] per (provider, model)
/// with the id encoded as `provider:model` (e.g. `copilot:claude-opus-4.8`) —
/// exactly the form `session/set_model` resolves back into a provider switch.
///
/// Couples to a Hermes internal function (no stable CLI exists); on any failure
/// it returns `Err`, and the caller falls back to [`list_models`].
///
/// It runs in the user's private helper folder
/// ([`fleetify_core::helper_cwd`]), not in a project: the inventory is the
/// same wherever it is read.
pub async fn list_provider_models() -> Result<(Vec<ModelInfo>, Option<String>)> {
    let py = resolve_hermes_python().ok_or_else(|| anyhow!("hermes venv python not found"))?;
    let cwd = fleetify_core::helper_cwd::helper_cwd()
        .map_err(|e| anyhow!("hermes model inventory: helper folder: {e}"))?;

    tracing::debug!(target: "hermes.discover", "list_provider_models: spawning {py:?}");
    let spawn = inventory_command(&py, &cwd).output();
    let output = match tokio::time::timeout(std::time::Duration::from_secs(20), spawn).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            tracing::warn!(target: "hermes.discover", "list_provider_models: spawn error: {e}");
            return Err(e.into());
        }
        Err(_) => {
            tracing::warn!(target: "hermes.discover", "list_provider_models: TIMED OUT after 20s");
            return Err(anyhow!("hermes model inventory timed out"));
        }
    };
    tracing::debug!(
        target: "hermes.discover",
        "list_provider_models: python exited status={:?} stdout={}B",
        output.status.code(),
        output.stdout.len()
    );
    if !output.status.success() {
        return Err(anyhow!(
            "hermes model inventory failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("non-zero exit")
        ));
    }
    let parsed: Value = serde_json::from_slice(&output.stdout)?;
    let arr = parsed
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("hermes model inventory: expected a `models` array"))?;
    let models: Vec<ModelInfo> = arr
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|v| v.as_str())?.to_string();
            let name = m
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string();
            Some(ModelInfo { id, name })
        })
        .collect();
    let current = parsed
        .get("current")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    tracing::debug!(
        target: "hermes.discover",
        "list_provider_models: parsed {} models, current={current:?}",
        models.len()
    );
    Ok((models, current))
}

/// Map Fleetify's `permission_mode` onto a Hermes ACP session mode id
/// (`default` / `accept_edits` / `dont_ask`). Hermes has no `plan` mode, so
/// `plan` (and unknown/default) map to the default → `None` (skip the call).
fn permission_mode_to_session_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "acceptEdits" => Some("accept_edits"),
        "bypassPermissions" | "dontAsk" => Some("dont_ask"),
        _ => None,
    }
}

/// Resolve the Python interpreter that ships **inside Hermes' venv** — the
/// one with `hermes_cli` importable. Derived from the resolved `hermes`
/// binary (its sibling `python(.exe)` in the same Scripts/bin dir). We
/// deliberately do NOT fall back to a PATH python: a system interpreter
/// almost certainly lacks `hermes_cli`, so `None` (→ caller degrades) is the
/// honest answer when the venv python isn't found.
fn resolve_hermes_python() -> Option<std::path::PathBuf> {
    let bin = resolve_hermes_bin()?;
    let dir = std::path::Path::new(&bin).parent()?;
    let names: &[&str] = if cfg!(windows) {
        &["python.exe"]
    } else {
        &["python3", "python"]
    };
    names.iter().map(|n| dir.join(n)).find(|p| p.exists())
}

/// ACP launch args. `HERMES_ACP_ARGS` (space-separated) overrides the default
/// `acp` subcommand — e.g. to drive a uvx distribution.
fn hermes_acp_args() -> Vec<String> {
    match std::env::var("HERMES_ACP_ARGS") {
        Ok(s) if !s.trim().is_empty() => s.split_whitespace().map(String::from).collect(),
        _ => vec!["acp".to_string()],
    }
}

/// ACP has no system-prompt slot, so when a system prompt is present we
/// prepend it as a leading text block ahead of the user's text. Empty ⇒ a
/// single user block.
fn compose_prompt_content(system_prompt: Option<&str>, msg: &str) -> serde_json::Value {
    super::prompt::acp_blocks(system_prompt, msg, super::prompt::Given::NotEmpty)
}

/// Decide whether to issue a `session/set_model` for the requested model.
/// Returns `Some(model)` only when a model was requested, differs from the
/// session's current model, and is actually offered by Hermes.
fn select_model_to_apply(
    requested: Option<&str>,
    current: &str,
    available: &[ModelInfo],
) -> Option<String> {
    match requested {
        // `"default"` is the picker's cold-start placeholder id (shown before
        // the live model list arrives) — never a real Hermes model, so skip it.
        Some("default") => None,
        // Apply when a model is requested, differs from current, and is
        // either offered OR the list is unknown yet (best-effort).
        Some(m)
            if m != current && (available.is_empty() || available.iter().any(|x| x.id == m)) =>
        {
            Some(m.to_string())
        }
        _ => None,
    }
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
    /// Models Hermes offered for this session — surfaced to the renderer
    /// for the live model picker (Phase 2).
    available_models: Vec<ModelInfo>,
}

pub struct HermesBridge {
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
    /// Prior Hermes ACP session id to resume via `session/load` instead of
    /// `session/new`. The chat router sets this from the persisted
    /// `session.claude_session_id` (which our `Init` event populated on the
    /// previous turn), mirroring the Claude bridge's resume wiring.
    pub resume_session_id: Option<String>,
    /// Optional system prompt (staff orchestrator / agent template). ACP has
    /// no system-prompt slot, so it's prepended as a leading text block via
    /// `compose_prompt_content` (Hermes concatenates all text blocks).
    pub system_prompt: Option<String>,
    /// Live tool-permission callback wired by the chat router. When set and
    /// the mode is not a bypass mode, Hermes's `session/request_permission`
    /// routes through here to the renderer's dialog.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    aborted: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

impl HermesBridge {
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
            system_prompt: None,
            permission_handler: None,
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

    /// Models Hermes offered for the current session (empty until the
    /// session is cold-started). Used by the renderer's live model picker.
    pub async fn available_models(&self) -> Vec<ModelInfo> {
        self.state
            .lock()
            .await
            .as_ref()
            .map(|s| s.available_models.clone())
            .unwrap_or_default()
    }

    /// Switch the live session's model via ACP `session/set_model`. Hermes
    /// returns an empty response, so update the current id locally and return
    /// the cached available list (the offered set does not change on a switch).
    pub async fn set_model(&self, model_id: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Hermes session not started"))?;
        st.client
            .call(
                "session/set_model",
                json!({ "sessionId": st.acp_session_id, "modelId": model_id }),
            )
            .await?;
        st.current_model_id = model_id.to_string();
        Ok(st.available_models.clone())
    }

    /// Set an arbitrary Hermes session config option (`effort`, …) on the live
    /// session via `session/set_config_option`, returning the refreshed model
    /// list. Mode switches are intercepted and routed to `session/set_mode`.
    /// Errors if the session isn't started.
    pub async fn set_config(&self, config_id: &str, value: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Hermes session not started"))?;
        // Mode switches use the standard ACP `session/set_mode`; everything
        // else falls through to the generic config-option call below.
        if config_id == "mode" {
            let mode = permission_mode_to_session_mode(value).unwrap_or("default");
            st.client
                .call(
                    "session/set_mode",
                    json!({ "sessionId": st.acp_session_id, "modeId": mode }),
                )
                .await?;
            return Ok(st.available_models.clone());
        }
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

    /// Lazily spawn `hermes acp`, run the ACP handshake (no `authenticate`),
    /// create the session, and apply model / mode. Idempotent.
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
            "hermes-agent",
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
                    &hermes_acp_args(),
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
                let bin = resolve_hermes_bin().unwrap_or_else(|| "hermes".to_string());
                // Multi-account isolation (no-op for the System account). On
                // Windows Hermes reads %LOCALAPPDATA%\hermes, which
                // `account_env` relocates — host paths, so they stop at the
                // boundary. Inside, Hermes reads its own state dir (the
                // official image mounts it at /opt/data).
                let mut envs: Vec<(String, String)> = if *in_container {
                    Vec::new()
                } else {
                    account_env.clone()
                };
                // Credentials that crossed the boundary (Tier A). Empty on
                // the host.
                envs.extend(preflight.envs.iter().cloned());
                let mut args = hermes_acp_args();
                args.extend(preflight.args.iter().cloned());

                let cmd = crate::services::container::spawn::command(
                    &crate::services::container::spawn::SpawnRequest {
                        target,
                        provider_id: "hermes-agent",
                        host_program: &bin,
                        args: &args,
                        envs: &envs,
                        cwd: &cwd,
                        pipe_stdin: true,
                    },
                )?;
                // The cwd hermes is TOLD about, which is not the one docker
                // got. session/new and session/load name the directory a
                // second time over the protocol; the host path does not
                // exist on hermes' side.
                let told = crate::services::container::spawn::agent_workdir(target, &cwd);
                (cmd, *in_container, told)
            }
        };

        let on_server = place.server().is_some();
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            if on_server {
                anyhow!("Couldn't start Hermes Agent on the server ({e}).")
            } else {
                anyhow!("Hermes CLI not found ({e}). Install: pip install \"hermes-agent[acp]\" (or see hermes-agent.nousresearch.com)")
            }
        })?;

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for hermes acp"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for hermes acp"))?;
        if let Some(stderr) = proc.stderr.take() {
            super::stderr_tail::drain_lines(stderr, |line| {
                tracing::debug!(target: "hermes.stderr", "{line}");
            });
        }

        let client = Arc::new(AcpClient::new());
        client.attach(stdout, stdin).await?;

        // Permission routing — bypass auto-allows, a wired handler asks the
        // renderer, neither auto-denies. The returned `optionId` is matched
        // by `kind` against the request's own options (see pick_*).
        let perm_mode = self.permission_mode.clone();
        let perm_handler = self.permission_handler.clone();
        client
            .on_permission_request(Arc::new(move |params: Value| {
                let bypass = matches!(
                    perm_mode.as_str(),
                    "bypassPermissions" | "dontAsk" | "dangerouslySkipPermissions"
                );
                let handler = perm_handler.clone();
                Box::pin(async move {
                    let options = params.get("options").cloned().unwrap_or(Value::Null);
                    let approve = if bypass {
                        true
                    } else if let Some(h) = handler {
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
                        h(tool_name, params.clone()).await
                    } else {
                        tracing::warn!(
                            target: "hermes.permission",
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

        // Handshake. Hermes needs NO `authenticate` — creds resolved from
        // ~/.hermes/ out of band.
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
            anyhow!("Hermes timed out after {INIT_TIMEOUT_SECS}s. Check that `hermes acp` runs locally.")
        })??;

        // Mount the merged MCP map (user registry + fleet built-ins) over
        // ACP. Hermes supports stdio MCP (the ACP baseline transport);
        // `to_acp_servers` emits the right shape and `ensure_stdio_env`
        // backfills the `env` field Hermes requires on stdio entries.
        // The attached servers' entries go only to an agent that advertises
        // http MCP in `initialize`; with servers attached and none, the turn
        // fails saying so. On a server: only the attached servers, through
        // the tunnel.
        let mcp_caps = crate::services::mcp_dispatch::acp_mcp_caps(&init);
        super::mcp::require_http_mcp(
            "Hermes Agent",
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

        // Resume a prior Hermes session via `session/load` when we have its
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
                        tracing::warn!(target: "hermes", "session/load failed ({e}); starting fresh");
                        new_session(mcp_servers).await?
                    }
                }
            }
            None => new_session(mcp_servers).await?,
        };
        let (mut current_model_id, available_models) = parse_session_models(&setup_res);

        // Apply the requested model via the standard ACP `session/set_model`;
        // its response is empty, so set the current id locally.
        if let Some(model) = select_model_to_apply(
            self.model_name.as_deref(),
            &current_model_id,
            &available_models,
        ) {
            match client
                .call(
                    "session/set_model",
                    json!({ "sessionId": acp_session_id, "modelId": model }),
                )
                .await
            {
                Ok(_) => current_model_id = model,
                Err(e) => tracing::warn!(target: "hermes", "set model failed: {e}"),
            }
        }

        // Apply session mode via the standard ACP `session/set_mode`
        // (best-effort). Hermes has no effort lever, so effort is not applied.
        if let Some(mode) = permission_mode_to_session_mode(&self.permission_mode) {
            let _ = client
                .call(
                    "session/set_mode",
                    json!({ "sessionId": acp_session_id, "modeId": mode }),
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
                target: "hermes",
                "model_override applied at session level via set_model, not per-message"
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
                            "hermes-agent",
                            &e.to_string(),
                            format!("Hermes start-up failed: {e}"),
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
                                error: "Hermes bridge: cold start did not initialise".into(),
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
                        "hermes".into()
                    } else {
                        model_label.clone()
                    },
                    tools_count: 0,
                })
                .await;

            // Surface Hermes's live model list so the composer can render a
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

            let content = compose_prompt_content(system_prompt.as_deref(), &msg_owned);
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
                        "hermes-agent",
                        &e.to_string(),
                        format!("Hermes prompt failed: {e}"),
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
        HermesBridge {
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
            system_prompt: self.system_prompt.clone(),
            permission_handler: self.permission_handler.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
