//! Codex CLI bridge over the V2 protocol (`codex app-server` stdio).
//!
//! Faithful port of `services/codex_bridge.py`. `CodexBridge` is the
//! desktop's host of the shared Codex driver (`fleetify_agents::codex`): the
//! driver speaks the app-server's JSON-RPC, opens the thread, answers
//! approvals in each method's own values and runs a turn; the bridge adds
//! what is the desktop's own (the permission mode's policy and sandbox, the
//! MCP servers in the thread's config, accounts, the approval dialog and the
//! question card) and starts the `codex` subprocess.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

use fleetify_agents::codex::{
    answer_approvals, app_server_args, open_thread, run_turn, CodexTurn, ThreadOpen,
};
// The engine reads the effort Codex will run at (`engine::bridge_setup`).
pub(crate) use fleetify_agents::codex::effort_to_codex;
pub use fleetify_agents::codex::protocol::{extract_diff_from_changes, parse_unified_diff};
use fleetify_agents::prompt::{ModeChange, PromptAnswer, PromptHost, PromptRequest, Prompter};

// Only the tests read these: they moved to the driver unchanged.
#[cfg(test)]
use fleetify_agents::codex::approval_response;
#[cfg(test)]
use fleetify_agents::codex::protocol::{
    codex_failure_event, codex_review_target, codex_signed_out, compose_input_text,
    extract_codex_error, item_to_tool_end, item_to_tool_start, item_to_tool_update,
    kind_to_tool_name, CODEX_NOT_LOGGED_IN,
};
#[cfg(test)]
use fleetify_agents::codex::turn::{accumulate_usage, context_of, UsageAcc};

use super::codex_client::CodexClient;
use super::BridgeEvent;

/// Fleet permission_mode → (approvalPolicy, sandbox). The table lives in
/// `capabilities::codex_policy`, which the spawn and dispatch clamps rank
/// from too; an id Codex doesn't know runs as `untrusted`.
fn permission_mode_to_codex(mode: &str) -> (&'static str, &'static str) {
    crate::providers::capabilities::codex_policy(mode).unwrap_or(("untrusted", "workspace-write"))
}

struct State {
    client: Arc<CodexClient>,
    _proc: Child,
    thread_id: String,
    current_turn_id: Arc<Mutex<Option<String>>>,
    model_label: String,
}

pub struct CodexBridge {
    pub session_id: String,
    pub project_path: String,
    pub permission_mode: String,
    pub model_name: Option<String>,
    pub effort: String,
    /// Independent sandbox tier override for Codex. When `Some`, overrides
    /// the sandbox value derived from `permission_mode` via
    /// `permission_mode_to_codex`. Validated against the three known values
    /// ("read-only", "workspace-write", "danger-full-access"); unknown values
    /// fall back to the derived sandbox silently.
    pub sandbox: Option<String>,
    /// Same gating semantics as ClaudeBridge::is_staff — `fleet_dispatch`
    /// is suppressed on staff sessions so they use the text-protocol
    /// dispatch path instead.
    pub is_staff: bool,
    /// Builtin template id (e.g. `"reverse_engineering"`) — opts the
    /// session into extra stdio MCPs like `fleet_reveng`.
    pub agent_template: Option<String>,
    /// No MCP servers at all, not even Fleet's built-ins: a side question's
    /// read-only turn. Off for every other turn.
    pub no_mcp: bool,
    /// The MCP entries of the servers attached to the session
    /// ([`ServerEntry`](crate::services::mcp_dispatch::ServerEntry)): none
    /// for staff or a container turn.
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,
    /// The Staff Agent's orchestrator prompt (incl. any global FLEET.md
    /// rules) or a template's system prompt. Codex has no
    /// system-prompt flag, so when set we prepend it to the turn's input item
    /// (see `compose_input_text`). None → message unchanged.
    pub system_prompt: Option<String>,
    /// Optional bridge-out callback for live tool-permission prompts.
    /// When set AND the permission mode requires user approval, the
    /// codex client's `on_approval_request` routes through this handler
    /// (which the chat router's WS layer wires to the renderer's
    /// permission dialog). Unset → auto-deny stub (back-compat for
    /// places that haven't migrated yet).
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Puts Codex's own questions (`item/tool/requestUserInput`) to the user
    /// on the app's card. Unset, they go unanswered.
    pub question_asker: Option<super::questions::Asker>,
    aborted: Arc<AtomicBool>,
    /// Advertise codex's method-wired slash commands only once per bridge
    /// (codex's app-server, unlike the ACP agents, never pushes one itself).
    slash_advertised: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

/// The sandbox tier codex is actually given.
///
/// On the host the user's (or the permission mode's) choice stands. Inside a
/// container it cannot: codex builds its sandbox from Landlock+seccomp on
/// Linux and Seatbelt on macOS, and an ordinary container exposes neither, so
/// `read-only` and `workspace-write` both fail to start rather than degrade.
/// The container is the enclosing boundary instead.
fn effective_sandbox(requested: &str, in_container: bool) -> &str {
    if in_container {
        crate::services::container::providers::CODEX_CONTAINER_SANDBOX
    } else {
        requested
    }
}

/// What one `codex app-server` launch is given.
struct CodexLaunch {
    /// Its command line.
    args: Vec<String>,
    /// The config `thread/start` carries: the MCP servers, as dotted-key
    /// overrides. `None` when there are none.
    thread_config: Option<Value>,
}

/// The argv and `thread/start` config for a launch with `effort`, the MCP
/// servers in `mcp_map` (none in a container), and the `extra_args` a
/// container preflight adds.
fn codex_launch(
    effort: &str,
    mcp_map: &std::collections::BTreeMap<String, Value>,
    in_container: bool,
    extra_args: &[String],
) -> CodexLaunch {
    let mut args = app_server_args(effort);
    args.extend(extra_args.iter().cloned());
    // The MCP servers ride `thread/start`, over stdin: they carry the
    // internal secret, OAuth bearers and the env and args of the user's
    // servers, and a command line is readable by every local user. The
    // dotted keys are the ones `-c` takes, so they merge into the user's
    // own codex config the same way.
    //
    // A container turn mounts none, as the ACP bridges do: the fleet
    // sidecars resolve to host paths that don't exist inside and the
    // backend URL points at the container's own loopback, and the
    // container doesn't get the secret or the user's tokens.
    let config = if in_container {
        Default::default()
    } else {
        crate::services::mcp_dispatch::to_codex_config(mcp_map)
    };
    CodexLaunch {
        args,
        thread_config: (!config.is_empty()).then_some(Value::Object(config)),
    }
}

impl CodexBridge {
    pub fn new(
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        permission_mode: impl Into<String>,
        model_name: Option<String>,
        effort: impl Into<String>,
        is_staff: bool,
        agent_template: Option<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            permission_mode: permission_mode.into(),
            model_name,
            effort: effort.into(),
            sandbox: None,
            is_staff,
            agent_template,
            no_mcp: false,
            servers: Vec::new(),
            system_prompt: None,
            permission_handler: None,
            question_asker: None,
            aborted: Arc::new(AtomicBool::new(false)),
            slash_advertised: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(None)),
        }
    }

    /// Builder-style hook so the chat router can inject the live
    /// permission callback after construction without bloating `new`'s
    /// arg list. Returning `Self` lets the caller chain it inline:
    /// `CodexBridge::new(...).with_permission_handler(handler)`.
    pub fn with_permission_handler(
        mut self,
        handler: super::permission::PermissionHandler,
    ) -> Self {
        self.permission_handler = Some(handler);
        self
    }

    async fn cold_start(
        &self,
        base_url_override: Option<String>,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }

        let (approval, derived_sandbox) = permission_mode_to_codex(&self.permission_mode);
        // Apply the user-selected sandbox override when it's one of the three
        // known Codex sandbox values. Unknown strings fall back to the derived
        // value so we never pass garbage to the codex CLI.
        let sandbox: &str = match self.sandbox.as_deref() {
            Some(s) if crate::providers::capabilities::CODEX_SANDBOXES.contains(&s) => s,
            Some(unknown) => {
                tracing::warn!(
                    target: "codex",
                    session_id = %self.session_id,
                    unknown_sandbox = unknown,
                    "codex: unknown sandbox value — falling back to derived sandbox '{derived_sandbox}'"
                );
                derived_sandbox
            }
            None => derived_sandbox,
        };
        // Where this turn actually runs. `Unsupported` fails cold_start with
        // the reason rather than falling through to a host spawn — an
        // `ssh://` path is also a valid POSIX path, so falling through is how
        // a session silently runs in the wrong place.
        let target = crate::services::exec_target::parse(&self.project_path);
        if let crate::services::exec_target::ExecTarget::Unsupported(reason) = &target {
            anyhow::bail!("{reason}");
        }
        let in_container = matches!(
            target,
            crate::services::exec_target::ExecTarget::Container { .. }
        );
        // A turn on a server: the context its check registered, and the
        // CLI's path there. The agent starts through the connection, with
        // nothing of this machine's account, routing or MCP registry.
        let server = super::spawn::server_context(&self.session_id, &target, "codex-cli")?;
        let on_server = server.is_some();

        // Everything that must hold before a container turn is worth
        // spawning: the CLI is actually installed inside (cached — the
        // picker's answer goes stale the moment the container is stopped or
        // replaced, but re-asking uncached cost a docker round trip on every
        // message), and a credential can reach it. Refusing here names the
        // fix; the alternative is the CLI's own opaque failure mid-stream.
        // A server turn's check did this already.
        let preflight = if on_server {
            crate::services::container::spawn::Preflight::default()
        } else {
            crate::services::container::spawn::preflight(&target, "codex-cli", mount_credentials)
                .await?
        };

        let bin = match &server {
            Some((_, program)) => program.clone(),
            None => which::which("codex")
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| "codex".to_string()),
        };

        // Args and env are both collected up front. In container mode they
        // have to be known before the argv exists: env becomes `-e` flags
        // ahead of the container id, and setting it on the Command afterwards
        // would attach it to the docker client instead of to the process
        // inside. That failure is silent — the agent just runs without its
        // key — which makes it the worst one available here.
        let mut envs: Vec<(String, String)> = Vec::new();
        // A server session uses no router (the turn clears it too): no
        // proxy URL reaches the server.
        if let Some(url) = base_url_override.as_ref().filter(|_| !on_server) {
            envs.push(("OPENAI_BASE_URL".to_string(), url.clone()));
        }
        // The merged MCP map (user registry + fleet builtins). Logged so a
        // missing fleet_dispatch on a non-staff session is visible without
        // strace-ing the spawn. On a server: only the attached servers,
        // through the tunnel, and none without one.
        let mcp_map = match &server {
            // a side question gets none
            _ if self.no_mcp => Default::default(),
            Some((run, _)) => run
                .tunnel_base()
                .map(|base| crate::services::mcp_dispatch::servers_via(&self.servers, &base))
                .unwrap_or_default(),
            None => self.mcp_map(),
        };
        let launch = codex_launch(&self.effort, &mcp_map, in_container, &preflight.args);
        tracing::info!(
            target: "codex",
            session_id = %self.session_id,
            is_staff = self.is_staff,
            agent_template = self.agent_template.as_deref().unwrap_or(""),
            in_container,
            mcp_mounted = ?mcp_map.keys().collect::<Vec<_>>(),
            "codex MCP servers built (none are sent to a container turn)"
        );
        let CodexLaunch {
            args,
            thread_config,
        } = launch;
        let cwd_raw = if self.project_path.is_empty() {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".to_string())
        } else {
            self.project_path.clone()
        };
        // Strip Windows verbatim (`\\?\`) prefix — see notes in
        // bridges/gemini.rs cold_start. Same defensive normalization
        // for pre-existing session rows whose project_path was stored
        // before this fix landed.
        let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw))
            .to_string_lossy()
            .into_owned();
        // Multi-account isolation (no-op for the System account). Skipped in
        // a container: HOME/XDG overrides are host paths and the container
        // has its own home, so forwarding them points codex at nothing. The
        // same on a server.
        if !in_container && !on_server {
            envs.extend(account_env.iter().cloned());
        }
        // Credentials that crossed the boundary (Tier A). Empty on the host.
        envs.extend(preflight.envs.iter().cloned());
        // On a server: the API key it gets from this machine (§9.4), when
        // the server's toggle allows it and the CLI isn't signed in there.
        // It travels inside the run's 0600 launch script only.
        if let Some((run, _)) = &server {
            envs.extend(run.forwarded_env.iter().cloned());
        }

        // Server → the run's ssh (`remote::run::spawn_agent`): the argv and
        // the env are staged there in a 0600 script, and the run stops with
        // the turn.
        let mut cmd = match &server {
            Some((run, program)) => {
                let run_id = crate::services::remote::agent_run::new_run_id();
                crate::services::remote::run::spawn_agent(
                    &self.session_id,
                    crate::services::remote::agent_run::AgentLaunch {
                        run_id: &run_id,
                        program,
                        args: &args,
                        envs: &envs,
                        workdir: &run.workdir,
                        path: Some(&run.path),
                        files: Vec::new(),
                    },
                )
                .await?
            }
            None => crate::services::container::spawn::command(
                &crate::services::container::spawn::SpawnRequest {
                    target: &target,
                    provider_id: "codex-cli",
                    host_program: &bin,
                    args: &args,
                    envs: &envs,
                    cwd: &cwd,
                    // The app-server conversation is long-lived JSON-RPC
                    // over stdin; `docker exec -i` carries it only because
                    // this is on.
                    pipe_stdin: true,
                },
            )?,
        };
        // The bridge (and with it this handle) lives for one turn: without
        // this the app-server and its MCP sidecars outlived every turn.
        cmd.kill_on_drop(true);

        let mut proc = cmd.spawn().map_err(|e| {
            if on_server {
                anyhow!("Couldn't start ssh for the agent on the server ({e}).")
            } else {
                anyhow!(
                    "Codex CLI not found ({e}). Install: `npm install -g @openai/codex` or see https://developers.openai.com/codex/cli"
                )
            }
        })?;
        tracing::info!(target: "codex", session_id = %self.session_id, pid = ?proc.id(), "codex: subprocess spawned");

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for codex app-server"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for codex app-server"))?;

        if let Some(stderr) = proc.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut r = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = r.next_line().await {
                    tracing::debug!(target: "codex.stderr", "{line}");
                }
            });
        }

        let client = Arc::new(CodexClient::new());
        client.attach(stdout, stdin).await?;

        // Approval handler routing:
        //   bypassPermissions / dontAsk → auto-allow (user opted out
        //     of prompts entirely).
        //   permission_handler set      → ship `(method, params)` to
        //     the renderer via the WS permission dialog and await the
        //     decision. Same flow the Python reference's `can_use_tool`
        //     callback drives.
        //   neither                     → fall back to auto-deny so
        //     unwired call sites still fail safely.
        // The driver answers each request in its method's own values.
        let approvals = DesktopApprovals {
            bypass: matches!(
                self.permission_mode.as_str(),
                "bypassPermissions" | "dontAsk" | "never"
            ),
            handler: self.permission_handler.clone(),
        };
        answer_approvals(&client, Prompter::new(Arc::new(approvals))).await;
        // Its questions, on the app's card.
        if let Some(ask) = self.question_asker.clone() {
            client
                .on_user_input(super::questions::codex_user_input(ask))
                .await;
        }

        // What codex is TOLD about itself, which is not what we told docker.
        //
        // * cwd — the container's own `/work…`, not the host path. `-w`
        //   already put the process there; handing thread/start the host path
        //   points codex at a directory that does not exist on its side, and
        //   the failure surfaces as a confusing missing-project error well
        //   after the spawn looked fine.
        // * sandbox — codex sandboxes itself with Landlock+seccomp (Linux) or
        //   Seatbelt (macOS), and a container exposes neither, so any other
        //   tier refuses to start. The container is the boundary instead.
        //   This rides the protocol, not argv: a `--sandbox` flag on
        //   `app-server` is silently ignored.
        let agent_cwd = crate::services::container::spawn::agent_workdir(&target, &cwd);
        let effective_sandbox = effective_sandbox(sandbox, in_container);
        if in_container && effective_sandbox != sandbox {
            tracing::info!(
                target: "codex",
                session_id = %self.session_id,
                requested = sandbox,
                effective = effective_sandbox,
                "codex: container replaces the CLI sandbox — Landlock/Seatbelt are unavailable inside"
            );
        }
        let thread_id = open_thread(
            &client,
            ThreadOpen {
                session_id: &self.session_id,
                cwd: &agent_cwd,
                sandbox: effective_sandbox,
                approval,
                model: self.model_name.as_deref(),
                config: thread_config,
            },
        )
        .await?;
        tracing::info!(target: "codex", session_id = %self.session_id, thread_id = %thread_id, "codex: thread/start OK — bridge READY");

        let model_label = self
            .model_name
            .clone()
            .unwrap_or_else(|| "gpt-5.4".to_string());

        *guard = Some(State {
            client,
            _proc: proc,
            thread_id,
            current_turn_id: Arc::new(Mutex::new(None)),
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
        let (tx, rx) = mpsc::channel::<BridgeEvent>(64);
        let bridge_tx = tx.clone();

        // Advertise codex's method-wired slash commands ONCE so the composer +
        // /help surface them. Codex's app-server doesn't push
        // `available_commands_update` like the ACP agents, so we synthesize the
        // set we route to app-server methods (today: `/review` → `review/start`).
        if !self.slash_advertised.swap(true, Ordering::SeqCst) {
            let _ = bridge_tx
                .send(BridgeEvent::SlashCommands {
                    commands: json!([{
                        "name": "review",
                        "description": "Review your uncommitted changes"
                    }]),
                })
                .await;
        }

        // model_override is not honoured at runtime for the Codex CLI
        // bridge: model is configured via TOML at app-server startup.
        // Documented Day-1 limit (v1.1 routing risk per spec).
        if ctx.model_override.is_some() {
            tracing::warn!(
                target: "codex",
                "Codex bridge: model_override not supported (TOML-only config). Ignoring."
            );
        }
        // base_url_override is applied as OPENAI_BASE_URL in the cold
        // start path. Once the app-server subprocess is up, mid-session
        // env changes don't take effect — first turn only.
        if let Some(ref url) = ctx.base_url_override {
            tracing::debug!(target: "codex", "Codex base_url_override request: {url} (only applies on cold start)");
        }
        // CLI subprocess bridges only get the base URL — codex-cli has
        // no hook for injecting custom HTTP headers into its outbound
        // calls. Day-1 proxy routing is OpenAI-only via the OpenAI
        // bridge's reqwest client; for Codex, extra_headers from the
        // active proxy gateway (e.g. Weave's bearer) are silently
        // dropped. See the E2E test-plan's "Known Day-1 limitations".
        if !ctx.extra_headers.is_empty() {
            tracing::warn!(
                target: "codex",
                "codex bridge: extra_headers from active proxy are ignored on CLI subprocess — \
                 proxy auth headers won't reach the upstream. Day-1 proxy routing is OpenAI-only."
            );
        }

        let session_id = self.session_id.clone();
        let state_mu = self.state.clone();
        let aborted = self.aborted.clone();
        let msg_owned = msg.to_string();
        let sys_prompt = self.system_prompt.clone();
        let needs_cold_start = state_mu.lock().await.is_none();
        let cold_starter = if needs_cold_start {
            Some(self.cold_start_fut(
                ctx.base_url_override.clone(),
                ctx.account_env.clone(),
                ctx.container_mount_credentials,
            ))
        } else {
            None
        };

        tokio::spawn(async move {
            if let Some(fut) = cold_starter {
                if let Err(e) = fut.await {
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "codex-cli",
                            &e.to_string(),
                            format!("Codex start-up failed: {e}"),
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

            let (client, thread_id, current_turn_id, model_label) = {
                let g = state_mu.lock().await;
                match g.as_ref() {
                    Some(s) => (
                        s.client.clone(),
                        s.thread_id.clone(),
                        s.current_turn_id.clone(),
                        s.model_label.clone(),
                    ),
                    None => {
                        let _ = bridge_tx
                            .send(BridgeEvent::Error {
                                error: "Codex bridge: cold start did not initialise".into(),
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

            run_turn(
                client,
                CodexTurn {
                    session_id,
                    thread_id,
                    model_label,
                    message: msg_owned,
                    system_prompt: sys_prompt,
                    current_turn_id,
                    aborted,
                    price: Some(crate::services::pricing::calculate_cost),
                },
                bridge_tx,
            )
            .await;
        });

        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        // On a server the run's kill goes first: it ends the agent there
        // even when the connection is gone, and a cold start still holding
        // the state then fails at once. The interrupt below may then wait
        // on a channel nobody answers, so it gets a few seconds.
        let on_server = matches!(
            crate::services::exec_target::parse(&self.project_path),
            crate::services::exec_target::ExecTarget::Ssh { .. }
        );
        if on_server {
            crate::services::remote::run::stop_runs(&self.session_id);
        }
        let g = self.state.lock().await;
        if let Some(state) = g.as_ref() {
            let turn_id = state.current_turn_id.lock().await.clone();
            if let Some(tid) = turn_id {
                let interrupt = state.client.turn_interrupt(&state.thread_id, &tid);
                if on_server {
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(5), interrupt).await;
                } else {
                    let _ = interrupt.await;
                }
            }
        }
    }

    /// The MCP servers this bridge hands Codex, by name: the session's (user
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

    /// The bridge a cold start runs on: this one's session and settings, with
    /// flags of its own.
    pub(crate) fn cold_start_copy(&self) -> Self {
        CodexBridge {
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            effort: self.effort.clone(),
            sandbox: self.sandbox.clone(),
            is_staff: self.is_staff,
            agent_template: self.agent_template.clone(),
            no_mcp: self.no_mcp,
            servers: self.servers.clone(),
            system_prompt: self.system_prompt.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            slash_advertised: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
            permission_handler: self.permission_handler.clone(),
            question_asker: self.question_asker.clone(),
        }
    }

    fn cold_start_fut(
        &self,
        base_url_override: Option<String>,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let bridge = self.cold_start_copy();
        Box::pin(async move {
            bridge
                .cold_start(base_url_override, account_env, mount_credentials)
                .await
        })
    }
}

/// The desktop's side of Codex's approval prompts. The permission mode is
/// read once, when the app-server starts: the bridge's mode is fixed.
struct DesktopApprovals {
    /// `bypassPermissions`, `dontAsk`, or Codex's own `never`: the user
    /// opted out of prompts entirely.
    bypass: bool,
    /// The renderer's permission dialog, when the chat router wired one.
    handler: Option<super::permission::PermissionHandler>,
}

#[async_trait::async_trait]
impl PromptHost for DesktopApprovals {
    async fn ask(&self, request: PromptRequest) -> Result<PromptAnswer> {
        let declined = PromptAnswer::Deny { message: None };
        if self.bypass {
            return Ok(PromptAnswer::allow());
        }
        if let Some(h) = &self.handler {
            let approved = h(request.tool_name, request.input).await;
            return Ok(if approved {
                PromptAnswer::allow()
            } else {
                declined
            });
        }
        tracing::warn!(
            target: "codex.approval",
            "auto-denied approval for {} — no permission_handler wired",
            request.tool_name
        );
        Ok(declined)
    }

    /// The request that carries it is still decided like any other: asked,
    /// or allowed in a bypass mode. This only leaves a trace in the log.
    fn mode_change(&self, change: ModeChange) {
        tracing::debug!(
            target: "codex.approval",
            via = %change.via,
            requested = ?change.requested,
            "codex asked to widen its permissions"
        );
    }
}

#[cfg(test)]
mod tests;
