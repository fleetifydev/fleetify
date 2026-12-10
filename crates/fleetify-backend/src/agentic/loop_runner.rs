//! The provider-agnostic agentic loop driver.
//!
//! Given a `ToolAdapter` (= "I know how to talk to my HTTP provider"),
//! drives the multi-turn conversation:
//!
//! ```text
//! init_history(system, user)
//! loop:
//!   outcome = adapter.execute_turn(history, catalog, sink)    // streams TextDelta etc.
//!   adapter.append_assistant(history, outcome)
//!   if outcome.tool_calls.is_empty(): break                    // model done
//!   for call in outcome.tool_calls:
//!     sink ← ToolStart(call)
//!     result = executor::execute(call, workspace, mode)        // permission-checked
//!     sink ← ToolEnd(result)
//!   adapter.append_tool_results(history, results)
//! ```
//!
//! Notes
//! -----
//!
//! - Tool execution is sequential, not parallel. Cursor parallelises
//!   reads but it's not worth the executor complexity for v1 — most
//!   turns have 1-3 tool calls and the slowest piece is the LLM, not the
//!   filesystem. Revisit if profiles show contention.
//!
//! - `MAX_TURNS` is a hard cap, not a soft warning. A misbehaving model
//!   that loops on the same tool would otherwise burn through the user's
//!   tokens silently; better to error out at turn 50 with a clear message.
//!
//! - The driver never panics on adapter / executor errors — it forwards
//!   `TurnEvent::Error` to the renderer and returns `Err`. The bridge
//!   wraps that in its existing error surface (BridgeEvent::Error).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use tokio::sync::mpsc;

use super::adapter::ToolAdapter;
use super::catalog::{RemoteTools, Tool};
use super::events::TurnEvent;
use super::executor::execute;
use super::permissions::{Mode, PermissionGate};
use super::workspace::Workspace;

/// Hard cap on turns per loop. 50 is generous — a real coding session
/// rarely exceeds 10-20; loops that go higher are almost always
/// pathological (model stuck repeating the same tool with no progress).
pub const MAX_TURNS: usize = 50;

// Nine args (adapter, workspace, mode, gate, prompt, message, catalog,
// sink, aborted) is past clippy's 7-arg default. Bundling into a config
// struct would add boilerplate at every call site for no readability
// gain; every arg here is genuinely independent and named at the call
// site.
#[allow(clippy::too_many_arguments)]
pub async fn drive_agentic_loop(
    adapter: &dyn ToolAdapter,
    workspace: &Workspace,
    mode: Mode,
    gate: &dyn PermissionGate,
    system_prompt: &str,
    user_message: String,
    catalog: &[Tool],
    sink: mpsc::Sender<TurnEvent>,
    aborted: Arc<AtomicBool>,
    remote: Option<&RemoteTools>,
) -> Result<()> {
    let mut history = adapter.init_history(system_prompt, &user_message);

    for turn in 0..MAX_TURNS {
        // Cooperative abort point between turns. We can't interrupt the
        // provider's in-flight HTTP request — but checking here means a
        // Stop click eventually terminates within one round-trip rather
        // than running the full MAX_TURNS budget.
        if aborted.load(Ordering::SeqCst) {
            return abort_loop(&sink, format!("aborted by user after turn {turn}")).await;
        }

        let outcome = match adapter.execute_turn(&history, catalog, &sink).await {
            Ok(o) => o,
            Err(e) => {
                let _ = sink
                    .send(TurnEvent::Error {
                        message: format!("provider error on turn {turn}: {e}"),
                    })
                    .await;
                return Err(e);
            }
        };

        if let Some((input, output)) = outcome.usage {
            let _ = sink
                .send(TurnEvent::Usage {
                    input_tokens: input,
                    output_tokens: output,
                })
                .await;
        }

        adapter.append_assistant(&mut history, &outcome);

        if outcome.tool_calls.is_empty() {
            // Model emitted no tool calls — turn is the final answer.
            return Ok(());
        }

        let mut results = Vec::with_capacity(outcome.tool_calls.len());
        for call in &outcome.tool_calls {
            // Stop can land while the provider is still streaming this
            // turn. Check before every call, so none of the turn's
            // writes or commands start once the user asked to stop.
            if aborted.load(Ordering::SeqCst) {
                return abort_loop(&sink, format!("aborted by user during turn {turn}")).await;
            }
            let _ = sink.send(TurnEvent::ToolStart { call: call.clone() }).await;
            // A running tool (a long `run_command`, a permission prompt)
            // stops as soon as the user aborts: dropping the future kills
            // the command's process tree.
            let result = tokio::select! {
                result = execute(call, workspace, mode, gate, remote) => result,
                () = abort_requested(&aborted) => {
                    return abort_loop(
                        &sink,
                        format!("aborted by user while `{}` was running", call.name),
                    )
                    .await;
                }
            };
            let _ = sink
                .send(TurnEvent::ToolEnd {
                    result: result.clone(),
                })
                .await;
            results.push(result);
        }
        adapter.append_tool_results(&mut history, &results);
    }

    let msg = format!(
        "agentic loop hit MAX_TURNS ({MAX_TURNS}) — model kept asking for tools without converging"
    );
    let _ = sink
        .send(TurnEvent::Error {
            message: msg.clone(),
        })
        .await;
    Err(anyhow!(msg))
}

/// Emit the abort as the loop's final event and end it.
async fn abort_loop(sink: &mpsc::Sender<TurnEvent>, message: String) -> Result<()> {
    let _ = sink.send(TurnEvent::Error { message }).await;
    Err(anyhow!("aborted"))
}

/// Resolve once `aborted` is set. The flag is a plain atomic shared with
/// the bridge, so poll it; a tenth of a second is quick enough for a Stop
/// click and costs nothing next to the tool it races.
async fn abort_requested(aborted: &AtomicBool) {
    while !aborted.load(Ordering::SeqCst) {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests;
