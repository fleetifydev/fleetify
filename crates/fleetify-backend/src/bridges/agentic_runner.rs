//! Bridge wrapper that drives the shared `agentic::drive_agentic_loop`
//! for any provider whose `ToolAdapter` is wired up, then translates the
//! loop's `TurnEvent` stream into the per-bridge `BridgeEvent` stream
//! the chat WS handler already speaks.
//!
//! Why a thin wrapper instead of one variant per adapter
//! -----------------------------------------------------
//!
//! `AnyBridge` already has 9 variants for the legacy bridges; adding one
//! per agentic provider (OpenAI-compat-agentic, Anthropic-agentic, ...)
//! would double the surface and the boilerplate dispatch matches in
//! `chat.rs`. Instead, ALL agentic flows land in a single
//! `AnyBridge::Agentic(Arc<AgenticBridgeRunner>)` variant. The runner
//! owns a `Box<dyn ToolAdapter>` and stays provider-agnostic — adding a
//! second provider adapter is one new branch in `chat.rs` (constructing
//! the right adapter) with zero changes here.
//!
//! Event translation
//! -----------------
//!
//! | TurnEvent              | BridgeEvent                                |
//! |------------------------|--------------------------------------------|
//! | TextDelta              | MessageDelta                               |
//! | ThinkingDelta          | Thinking                                   |
//! | ToolStart { call }     | ToolStart { tool_id, name, input }         |
//! | ToolEnd  { result }    | ToolEnd  { tool_id, output, is_error }     |
//! | Usage   { in, out }    | Cost { usage, cost_usd, model }            |
//! | Error   { message }    | Error { error }                            |
//!
//! Plus a synthetic `Init` at the start (so the renderer's existing
//! session-init plumbing fires) and a `Status::done` at the end.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

use crate::agentic::{
    catalog_v1, drive_agentic_loop, Mode, PermissionGate, RemoteTools, Tool, ToolAdapter, ToolCall,
    ToolResult, TurnEvent, Workspace,
};

use super::BridgeEvent;

/// In-flight permission requests keyed by call_id. The bridge inserts on
/// ask() and the HTTP endpoint pops + signals when the user clicks
/// Approve/Deny in the renderer. `abort()` drains the map with a deny
/// to unblock any executor waiting on a oneshot the user will never
/// answer.
type PendingPermissions = Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>;

/// Gate that emits a `TurnEvent::PermissionRequest` and blocks on the
/// matching answer, which the turn's prompt resolver delivers
/// ([`AgenticBridgeRunner::resolve_permission`]) by call_id. It waits until
/// answered: the prompt lives in the session's prompts, which Stop,
/// Interrupt and the turn's end cancel (a deny), so there is no timeout.
/// Aborting the bridge also drains pending senders with deny so anything
/// waiting wakes up.
struct InteractiveGate {
    sink: mpsc::Sender<TurnEvent>,
    pending: PendingPermissions,
}

#[async_trait::async_trait]
impl PermissionGate for InteractiveGate {
    /// Asks and waits for the answer, with no timeout. A dropped sender
    /// (the bridge aborted, the turn's prompts cancelled) denies.
    async fn ask(&self, call_id: &str, tool_name: &str, input: &Value) -> bool {
        let (tx, rx) = oneshot::channel::<bool>();
        self.pending.lock().insert(call_id.to_string(), tx);
        let sent = self
            .sink
            .send(TurnEvent::PermissionRequest {
                call_id: call_id.to_string(),
                tool_name: tool_name.to_string(),
                input: input.clone(),
            })
            .await;
        if sent.is_err() {
            // Nobody reads the turn's events any more, so nobody can be
            // asked: deny now rather than wait for an answer that can't come.
            self.pending.lock().remove(call_id);
            return false;
        }

        match rx.await {
            Ok(decision) => decision,
            Err(_) => {
                // Sender dropped: clean up the entry (no longer of
                // interest) and deny so the model adapts.
                self.pending.lock().remove(call_id);
                false
            }
        }
    }
}

pub struct AgenticBridgeRunner {
    pub session_id: String,
    pub model: String,
    pub adapter: Arc<dyn ToolAdapter>,
    pub workspace: Workspace,
    pub mode: Mode,
    pub system_prompt: String,
    pub catalog: Vec<Tool>,
    /// The tools of the servers attached to the session, when any; their
    /// entries are in `catalog` too ([`RemoteTools::catalog`]).
    pub remote: Option<Arc<RemoteTools>>,
    /// Abort flag of the turn in flight. Each `send_message` installs a
    /// fresh one, so starting a new turn never clears the Stop of a loop
    /// that is still winding down; `abort` sets the current one.
    aborted: Mutex<Arc<AtomicBool>>,
    /// In-flight permission gates. Reused across send_message calls so
    /// the HTTP endpoint can route a click to whichever turn fired the
    /// request, even if a new turn started by then.
    pending: PendingPermissions,
    /// The user's remote MCP servers as tools, connected at the first turn
    /// and kept for the session's later turns.
    mcp: Arc<tokio::sync::OnceCell<Arc<crate::agentic::mcp_tools::McpToolset>>>,
}

impl AgenticBridgeRunner {
    pub fn new(
        session_id: impl Into<String>,
        model: impl Into<String>,
        adapter: Arc<dyn ToolAdapter>,
        workspace: Workspace,
        mode: Mode,
        system_prompt: impl Into<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            model: model.into(),
            adapter,
            workspace,
            mode,
            system_prompt: system_prompt.into(),
            catalog: catalog_v1(),
            remote: None,
            mcp: Arc::new(tokio::sync::OnceCell::new()),
            aborted: Mutex::new(Arc::new(AtomicBool::new(false))),
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn abort(&self) {
        // Cooperative flag the loop driver checks between turns and
        // tool calls.
        self.aborted.lock().store(true, Ordering::SeqCst);
        // Drain in-flight permission asks with deny so any awaiting
        // executor wakes up immediately. Without this, a runner that's
        // mid-ask would block in the InteractiveGate, which has no timeout,
        // even though abort() was clicked.
        let drained: Vec<_> = self.pending.lock().drain().collect();
        for (_, tx) in drained {
            let _ = tx.send(false);
        }
    }

    /// Resolve a pending permission request. Called when the
    /// `permission_response` WebSocket command arrives, as the user clicks
    /// Approve / Deny in the renderer. Returns true if the call_id
    /// matched a pending request (signal delivered), false if no such
    /// request was waiting (stale click, timeout already fired, etc.).
    pub fn resolve_permission(&self, call_id: &str, approved: bool) -> bool {
        let entry = self.pending.lock().remove(call_id);
        match entry {
            Some(tx) => tx.send(approved).is_ok(),
            None => false,
        }
    }

    pub async fn send_message(
        &self,
        msg: &str,
        _ctx: super::BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        // A fresh abort flag per turn: a session aborted earlier can send
        // new messages, and an aborted loop that hasn't finished yet keeps
        // its own (set) flag instead of being revived by this reset.
        let aborted = Arc::new(AtomicBool::new(false));
        *self.aborted.lock() = aborted.clone();

        let (be_tx, be_rx) = mpsc::channel::<BridgeEvent>(256);

        let adapter = self.adapter.clone();
        let workspace = self.workspace.clone();
        let mode = self.mode;
        let system_prompt = self.system_prompt.clone();
        let mut catalog = self.catalog.clone();
        let remote = self.remote.clone();
        let mcp_cell = self.mcp.clone();
        let pending = self.pending.clone();
        let session_id = self.session_id.clone();
        let model = self.model.clone();
        let user_message = msg.to_string();

        tokio::spawn(async move {
            // The user's remote MCP servers join the catalog (connected once
            // per session, through the MCP gateway). Not for a session that
            // runs on a server: it gets none of the user's own MCP servers.
            let mcp = if remote.is_some() {
                Arc::new(crate::agentic::mcp_tools::McpToolset::default())
            } else {
                mcp_cell
                    .get_or_init(|| async {
                        Arc::new(crate::agentic::mcp_tools::McpToolset::discover(&session_id).await)
                    })
                    .await
                    .clone()
            };
            catalog.extend(mcp.tools().iter().cloned());
            // Init + status:running mirror what the legacy bridges emit
            // so the renderer's session-init plumbing fires identically.
            let _ = be_tx
                .send(BridgeEvent::Init {
                    session_id: session_id.clone(),
                    claude_session_id: Some(session_id.clone()),
                    model: model.clone(),
                    tools_count: catalog.len(),
                })
                .await;
            let _ = be_tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;

            let (te_tx, te_rx) = mpsc::channel::<TurnEvent>(256);

            // Translator: drain TurnEvents, push BridgeEvents. Spawned
            // independently so the loop driver isn't blocked by a slow
            // WS consumer.
            let translator_be_tx = be_tx.clone();
            let translator_model = model.clone();
            let translator = tokio::spawn(async move {
                translate_turn_events(te_rx, translator_be_tx, translator_model).await;
            });

            // Permission gate uses the TurnEvent sink to publish
            // PermissionRequest events to the renderer, then awaits a
            // resolve_permission() callback (routed via the HTTP
            // endpoint) via its own oneshot map.
            let gate = InteractiveGate {
                sink: te_tx.clone(),
                pending: pending.clone(),
            };

            // Drive the loop. Ignored error: drive_agentic_loop emits a
            // TurnEvent::Error before returning Err, so the translator
            // forwards it as BridgeEvent::Error — we don't need to
            // double-handle here.
            let _ = crate::agentic::mcp_tools::scope(
                mcp,
                drive_agentic_loop(
                    adapter.as_ref(),
                    &workspace,
                    mode,
                    &gate,
                    &system_prompt,
                    user_message,
                    &catalog,
                    te_tx,
                    aborted,
                    remote.as_deref(),
                ),
            )
            .await;

            // Explicit drop: `gate` holds its own clone of the TurnEvent
            // sink (so PermissionRequest events still reach the renderer
            // mid-turn). Without dropping it here the translator below
            // would hang forever waiting on a `te_rx.recv()` whose final
            // sender clone is still alive in the gate. Cost us a 60s
            // hang during testing before the fix landed.
            drop(gate);

            // Wait for the translator to drain remaining TurnEvents
            // before we close the BridgeEvent channel — otherwise the
            // final Error / Usage events get dropped on the floor.
            let _ = translator.await;

            let _ = be_tx
                .send(BridgeEvent::Status {
                    status: "done".into(),
                })
                .await;
        });

        Ok(be_rx)
    }
}

async fn translate_turn_events(
    mut te_rx: mpsc::Receiver<TurnEvent>,
    be_tx: mpsc::Sender<BridgeEvent>,
    model: String,
) {
    while let Some(te) = te_rx.recv().await {
        let be = match te {
            TurnEvent::TextDelta { text } => BridgeEvent::MessageDelta { text },
            TurnEvent::ThinkingDelta { text } => BridgeEvent::Thinking { text },
            TurnEvent::ToolStart { call } => {
                let ToolCall { id, name, input } = call;
                BridgeEvent::ToolStart {
                    tool_id: id,
                    name,
                    input,
                }
            }
            TurnEvent::ToolEnd { result } => {
                let ToolResult {
                    tool_call_id,
                    content,
                    is_error,
                } = result;
                BridgeEvent::ToolEnd {
                    tool_id: tool_call_id,
                    output: content,
                    is_error,
                }
            }
            TurnEvent::Usage {
                input_tokens,
                output_tokens,
            } => BridgeEvent::Cost {
                usage: json!({
                    "input_tokens": input_tokens,
                    "output_tokens": output_tokens,
                    // Compat with the existing Cost-event consumers that
                    // expect these fields. Agentic flows don't surface
                    // cache hits today (provider deltas don't include
                    // cached_tokens in their per-chunk usage); leave 0.
                    "cache_read_tokens": 0,
                    "cache_write_tokens": 0,
                }),
                // Pricing calculation is a follow-up — needs the per-
                // model rate table the legacy bridges already wire up
                // via `services::pricing`. Default 0 here keeps the
                // wire shape valid; renderer shows "—" for unknown cost.
                cost_usd: 0.0,
                model: model.clone(),
            },
            TurnEvent::PermissionRequest {
                call_id,
                tool_name,
                input,
            } => BridgeEvent::PermissionRequest {
                call_id,
                tool_name,
                input,
            },
            TurnEvent::Error { message } => BridgeEvent::Error { error: message },
        };
        if be_tx.send(be).await.is_err() {
            break; // Consumer dropped — no point continuing.
        }
    }
}

#[cfg(test)]
mod tests;
