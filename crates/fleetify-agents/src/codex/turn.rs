//! One Codex turn on an open thread: the notifications the app-server sends
//! while it runs, read into [`BridgeEvent`]s, until `turn/completed`, a
//! Stop, the app-server going away, or a long silence.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};

use super::client::CodexClient;
use super::protocol::{
    codex_failure_event, codex_review_target, compose_input_text, item_to_tool_end,
    item_to_tool_start, item_to_tool_update,
};
use crate::{BridgeEvent, PriceFn};

/// How long a turn may go without a single frame from the app-server (and
/// with no approval waiting on the user) before it is treated as hung.
/// Stop ends a turn at any time; this only frees a session whose
/// app-server went silent.
pub const CODEX_TURN_IDLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// What one turn on an open thread is given.
pub struct CodexTurn {
    /// The session's own id, which `Init` carries and the log names.
    pub session_id: String,
    /// The thread `open_thread` returned.
    pub thread_id: String,
    /// The model the turn's events and its price name.
    pub model_label: String,
    /// The user's message. A bare `/review` reviews the uncommitted changes.
    pub message: String,
    /// Put ahead of the message: the app-server has no slot of its own for it.
    pub system_prompt: Option<String>,
    /// Where the running turn's id goes, for `turn/interrupt`.
    pub current_turn_id: Arc<Mutex<Option<String>>>,
    /// Set to stop waiting for the turn.
    pub aborted: Arc<AtomicBool>,
    /// The price of the turn's tokens; without it the cost is 0.
    pub price: Option<PriceFn>,
}

/// Runs one turn on `client`'s thread and sends its events on `bridge_tx`:
/// `running`, `Init`, what the agent does, its usage, stats and cost, any
/// error, then `done`.
pub async fn run_turn(
    client: Arc<CodexClient>,
    turn: CodexTurn,
    bridge_tx: mpsc::Sender<BridgeEvent>,
) {
    let CodexTurn {
        session_id,
        thread_id,
        model_label,
        message: msg_owned,
        system_prompt: sys_prompt,
        current_turn_id,
        aborted,
        price,
    } = turn;
    let _ = bridge_tx
        .send(BridgeEvent::Status {
            status: "running".into(),
        })
        .await;
    let _ = bridge_tx
        .send(BridgeEvent::Init {
            session_id: session_id.clone(),
            claude_session_id: Some(thread_id.clone()),
            model: model_label.clone(),
            tools_count: 0,
        })
        .await;

    let usage_acc = Arc::new(Mutex::new(UsageAcc::default()));
    let turn_started = std::time::Instant::now();

    // the account's billing and plan windows: read as the turn starts (in the background,
    // so the turn is not held up), and kept current by the app-server's own updates
    {
        let (c, tx) = (client.clone(), bridge_tx.clone());
        tokio::spawn(async move { read_usage(&c, &tx, true).await });
    }
    let tx_limits = bridge_tx.clone();
    client
        .on_notification(
            "account/rateLimits/updated",
            Arc::new(move |params: Value| {
                let tx = tx_limits.clone();
                Box::pin(async move {
                    if let Some(rl) = params.get("rateLimits") {
                        let windows = crate::usage::codex_windows(rl);
                        if !windows.is_empty() {
                            let _ = tx
                                .send(BridgeEvent::Usage {
                                    provider: "codex".into(),
                                    billing: None,
                                    plan: crate::usage::codex_plan(rl),
                                    windows: json!(windows),
                                })
                                .await;
                        }
                    }
                })
            }),
        )
        .await;

    // Surface codex-reported errors (e.g. an unsupported model) so a
    // failed turn shows the real reason instead of an empty reply.
    // `error_emitted` dedups the dedicated `error` notification against
    // the `turn.error` on a failed `turn/completed`.
    let error_emitted = Arc::new(AtomicBool::new(false));
    let tx_err = bridge_tx.clone();
    let err_flag = error_emitted.clone();
    client
        .on_notification(
            "error",
            Arc::new(move |params: Value| {
                let tx = tx_err.clone();
                let flag = err_flag.clone();
                Box::pin(async move {
                    // Codex retries this one itself; reporting it
                    // would show a transient blip as the turn's
                    // failure and hide the real error, if any.
                    if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
                        return;
                    }
                    if let Some(ev) = codex_failure_event(&params) {
                        if !flag.swap(true, Ordering::SeqCst) {
                            let _ = tx.send(ev).await;
                        }
                    }
                })
            }),
        )
        .await;

    // ── Notification handlers (registered before turn/start) ──
    let tx_msg = bridge_tx.clone();
    client
        .on_notification(
            "item/agentMessage/delta",
            Arc::new(move |params: Value| {
                let tx = tx_msg.clone();
                Box::pin(async move {
                    // Per AgentMessageDeltaNotification.json: `delta`
                    // IS the string; tolerate nested {text:...} for
                    // pre-release builds.
                    let text = match params.get("delta") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Object(o)) => o
                            .get("text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        _ => params
                            .get("text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    };
                    if !text.is_empty() {
                        let _ = tx.send(BridgeEvent::MessageDelta { text }).await;
                    }
                })
            }),
        )
        .await;

    let turn_id_started = current_turn_id.clone();
    client
        .on_notification(
            "turn/started",
            Arc::new(move |params: Value| {
                let cell = turn_id_started.clone();
                Box::pin(async move {
                    // Schema: params.turn.id (defensive fallback to
                    // turnId / turn_id for pre-release builds).
                    let tid = params
                        .get("turn")
                        .and_then(|t| t.get("id"))
                        .and_then(|v| v.as_str())
                        .or_else(|| params.get("turnId").and_then(|v| v.as_str()))
                        .or_else(|| params.get("turn_id").and_then(|v| v.as_str()))
                        .map(String::from);
                    if let Some(t) = tid {
                        *cell.lock().await = Some(t);
                    }
                })
            }),
        )
        .await;

    let turn_done = Arc::new(tokio::sync::Notify::new());
    let turn_done_completed = turn_done.clone();
    let acc_completed = usage_acc.clone();
    let sid_for_complete_log = session_id.clone();
    let tx_turn_err = bridge_tx.clone();
    let err_flag_turn = error_emitted.clone();
    client
                .on_notification(
                    "turn/completed",
                    Arc::new(move |params: Value| {
                        let notify = turn_done_completed.clone();
                        let acc = acc_completed.clone();
                        let sid_log = sid_for_complete_log.clone();
                        let tx = tx_turn_err.clone();
                        let flag = err_flag_turn.clone();
                        Box::pin(async move {
                            tracing::info!(target: "codex", session_id = %sid_log, "codex: turn/completed received");
                            // A failed turn carries `turn.error`; surface it if
                            // the dedicated `error` notification didn't already.
                            if let Some(ev) = params.get("turn").and_then(codex_failure_event) {
                                if !flag.swap(true, Ordering::SeqCst) {
                                    let _ = tx.send(ev).await;
                                }
                            }
                            accumulate_usage(&acc, &params).await;
                            notify.notify_one();
                        })
                    }),
                )
                .await;

    let acc_tokens = usage_acc.clone();
    let tx_ctx = bridge_tx.clone();
    client
        .on_notification(
            "thread/tokenUsage/updated",
            Arc::new(move |params: Value| {
                let acc = acc_tokens.clone();
                let tx = tx_ctx.clone();
                Box::pin(async move {
                    accumulate_usage(&acc, &params).await;
                    if let Some((used, window)) = context_of(&params) {
                        let _ = tx.send(BridgeEvent::Context { used, window }).await;
                    }
                })
            }),
        )
        .await;

    let tx_started = bridge_tx.clone();
    client
        .on_notification(
            "item/started",
            Arc::new(move |params: Value| {
                let tx = tx_started.clone();
                Box::pin(async move {
                    if let Some((id, name, input)) = item_to_tool_start(&params) {
                        let _ = tx
                            .send(BridgeEvent::ToolStart {
                                tool_id: id,
                                name,
                                input,
                            })
                            .await;
                    }
                })
            }),
        )
        .await;

    let tx_completed = bridge_tx.clone();
    client
        .on_notification(
            "item/completed",
            Arc::new(move |params: Value| {
                let tx = tx_completed.clone();
                Box::pin(async move {
                    // Surface diff details (file_path / old_string /
                    // new_string) as a ToolUpdate BEFORE the ToolEnd
                    // so the renderer's Edit card carries the diff
                    // body inline.
                    if let Some((id, patch)) = item_to_tool_update(&params) {
                        let _ = tx
                            .send(BridgeEvent::ToolUpdate {
                                tool_id: id,
                                input: patch,
                            })
                            .await;
                    }
                    if let Some((id, output, is_error)) = item_to_tool_end(&params) {
                        let _ = tx
                            .send(BridgeEvent::ToolEnd {
                                tool_id: id,
                                output,
                                is_error,
                            })
                            .await;
                    }
                })
            }),
        )
        .await;

    // Send the prompt as a single text input item.
    tracing::info!(target: "codex", session_id = %session_id, "codex: turn/start START");
    // `/review` routes to the app-server `review/start` method (it streams
    // a turn just like `turn/start`); everything else is a normal turn.
    let turn_res = if let Some(target) = codex_review_target(&msg_owned) {
        tracing::info!(target: "codex", session_id = %session_id, "codex: /review → review/start");
        client.review_start(&thread_id, target).await
    } else {
        let input_items = json!([{ "type": "text", "text": compose_input_text(sys_prompt.as_deref(), &msg_owned) }]);
        client.turn_start(&thread_id, input_items, None).await
    };
    tracing::info!(target: "codex", session_id = %session_id, turn_start_ok = turn_res.is_ok(), "codex: turn/start returned — waiting for turn/completed");

    // Wait for turn/completed, abort, the app-server going away, or
    // a long silence. A wall-clock ceiling (it was 90 s) declared
    // long turns done while Codex was still running tests or
    // waiting on an approval, and its output was then lost. The
    // idle clock restarts with every frame Codex sends and stands
    // still while an approval waits on the user. Nothing to wait
    // for if turn/start itself failed.
    if turn_res.is_ok() {
        loop {
            tokio::select! {
                _ = turn_done.notified() => break,
                _ = wait_aborted(aborted.clone()) => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {
                    if !client.is_running().await {
                        tracing::warn!(
                            target: "codex",
                            session_id = %session_id,
                            "codex: app-server exited before turn/completed"
                        );
                        break;
                    }
                    if client.idle_for() >= CODEX_TURN_IDLE_LIMIT {
                        tracing::warn!(
                            target: "codex",
                            session_id = %session_id,
                            idle_secs = CODEX_TURN_IDLE_LIMIT.as_secs(),
                            "codex: no frame from the app-server for too long — ending the turn so the session unlocks"
                        );
                        break;
                    }
                }
            }
        }
    }

    // the windows after this turn's use, before `done` closes the turn's stream
    read_usage(&client, &bridge_tx, false).await;

    // how the turn went: how long it took and its tokens (Codex reports no more than that per turn)
    {
        let u = usage_acc.lock().await.clone();
        let _ = bridge_tx
            .send(BridgeEvent::TurnStats {
                detail: json!({
                    "duration_ms": turn_started.elapsed().as_millis() as u64,
                    "models": if u.has_any() { json!([{
                        "model": model_label,
                        "input": u.input_tokens,
                        "output": u.output_tokens,
                        "cache_read": u.cache_read_tokens,
                        "cache_write": u.cache_write_tokens,
                        "web_searches": 0,
                    }]) } else { json!([]) },
                }),
            })
            .await;
    }

    let final_usage = usage_acc.lock().await.clone();
    if final_usage.has_any() {
        let cost_usd = price.map_or(0.0, |price| {
            price(
                &model_label,
                final_usage.input_tokens as i64,
                final_usage.output_tokens as i64,
                final_usage.cache_read_tokens as i64,
                final_usage.cache_write_tokens as i64,
            )
        });
        let _ = bridge_tx
            .send(BridgeEvent::Cost {
                usage: final_usage.to_json(),
                cost_usd,
                model: model_label.clone(),
            })
            .await;
    }

    if let Err(e) = turn_res {
        if !error_emitted.swap(true, Ordering::SeqCst) {
            let _ = bridge_tx
                .send(BridgeEvent::sign_in_or_error(
                    "codex-cli",
                    &e.to_string(),
                    format!("Codex turn/start failed: {e}"),
                ))
                .await;
        }
    }

    let _ = bridge_tx
        .send(BridgeEvent::Status {
            status: "done".into(),
        })
        .await;
}

async fn wait_aborted(aborted: Arc<AtomicBool>) {
    loop {
        if aborted.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

// ── Usage accumulator ────────────────────────────────────────────
/// A turn's tokens, summed over its requests.
#[derive(Clone, Default, Debug)]
pub struct UsageAcc {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}
impl UsageAcc {
    pub fn has_any(&self) -> bool {
        self.input_tokens + self.output_tokens + self.cache_read_tokens + self.cache_write_tokens
            > 0
    }
    pub fn to_json(&self) -> Value {
        json!({
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "cache_read_tokens": self.cache_read_tokens,
            "cache_write_tokens": self.cache_write_tokens,
        })
    }
}

/// How full the thread's context window is, from `thread/tokenUsage/updated`: the last request's
/// tokens (reasoning is not kept in the context) against `modelContextWindow`.
pub fn context_of(params: &Value) -> Option<(u64, u64)> {
    let tu = params.get("tokenUsage")?;
    let window = tu.get("modelContextWindow")?.as_u64().filter(|w| *w > 0)?;
    let last = tu.get("last")?;
    let n = |k: &str| last.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let total = last
        .get("totalTokens")
        .and_then(|x| x.as_u64())
        .unwrap_or_else(|| n("inputTokens") + n("outputTokens"));
    Some((total.saturating_sub(n("reasoningOutputTokens")), window))
}

/// How the Codex account is billed (`account/read`, when `with_account`) and how much of its
/// plan's windows it has used (`account/rateLimits/read`), sent as one `Usage` event. Each call is
/// bounded: an older app-server without these methods, or a slow backend, only means no event.
pub async fn read_usage(
    client: &Arc<CodexClient>,
    tx: &mpsc::Sender<BridgeEvent>,
    with_account: bool,
) {
    let bound = std::time::Duration::from_secs(3);
    let (mut billing, mut plan) = (None, None);
    if with_account {
        if let Ok(Ok(v)) = tokio::time::timeout(bound, client.call("account/read", json!({}))).await
        {
            (billing, plan) = crate::usage::codex_billing(&v);
        }
    }
    let mut windows = Vec::new();
    if let Ok(Ok(v)) = tokio::time::timeout(
        bound,
        client.call(
            "account/rateLimits/read",
            json!({ "excludeResetCreditDetails": true }),
        ),
    )
    .await
    {
        if let Some(rl) = v.get("rateLimits") {
            windows = crate::usage::codex_windows(rl);
            if plan.is_none() {
                plan = crate::usage::codex_plan(rl);
            }
        }
    }
    if billing.is_some() || !windows.is_empty() {
        let _ = tx
            .send(BridgeEvent::Usage {
                provider: "codex".into(),
                billing,
                plan,
                windows: json!(windows),
            })
            .await;
    }
}

/// Fold one usage report into the per-turn accumulator, from exactly one
/// source: V2's `tokenUsage.last` (this request), else a flat `usage`, else
/// the payload itself. V2 sends `last` and the running `total` together on
/// every update; adding both (and the root) counted each request several
/// times over.
pub async fn accumulate_usage(acc: &Arc<Mutex<UsageAcc>>, params: &Value) {
    let src = params
        .get("tokenUsage")
        .and_then(|t| t.get("last"))
        .filter(|v| v.is_object())
        .or_else(|| params.get("usage").filter(|v| v.is_object()))
        .unwrap_or(params);
    if !src.is_object() {
        return;
    }
    let first = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| src.get(*k).and_then(Value::as_u64))
    };
    let mut guard = acc.lock().await;
    if let Some(v) = first(&["inputTokens", "input_tokens"]) {
        guard.input_tokens += v;
    }
    if let Some(v) = first(&["outputTokens", "output_tokens"]) {
        guard.output_tokens += v;
    }
    if let Some(v) = first(&[
        "cachedInputTokens",
        "cached_input_tokens",
        "cache_read_tokens",
    ]) {
        guard.cache_read_tokens += v;
    }
    if let Some(v) = first(&["reasoningOutputTokens", "reasoning_output_tokens"]) {
        guard.output_tokens += v;
    }
}
