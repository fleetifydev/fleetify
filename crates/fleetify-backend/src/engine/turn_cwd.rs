//! The working directory a user's turn runs its agent in.

use super::*;

/// Where the agent of a user's turn of `session` runs: its worktree or
/// project folder, or for a `docker-run` session the `docker://` marker of
/// the container provisioned for it, with the provisioning steps sent to the
/// turn's windows. The error is why the container could not be readied.
pub(super) async fn user_turn_cwd(
    st: &AppState,
    ctx: &TurnContext,
    session: &Session,
) -> Result<String, String> {
    let sid = session.id.clone();
    // Tool-based bridge selection (parity with chat.py). Codex/
    // SdkBridge land later in Phase 2; unknown tool → faithful error.
    //
    // `agent_cwd` is the working directory the bridge spawns the CLI
    // in. When `worktree_path` is populated (use_worktree=true sessions
    // — see services::worktree::ensure_worktree) we use the worktree
    // checkout so every file the agent creates, every `git` invocation
    // it makes, every relative path it resolves lands INSIDE the
    // session's isolated `.fleetify-worktrees/<id>/` rather than
    // bleeding into the source repo. Falls back to `project_path` for
    // in-place sessions (use_worktree=false).
    let agent_cwd = session
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| session.project_path.clone());
    // A `docker-run` session provisions its container HERE, on the first turn
    // — not when the user picked an image. A picker click should not start a
    // container the user may abandon, and a draft session has no row to
    // attach one to yet; same timing as the worktree carve.
    //
    // On success `agent_cwd` becomes the `docker://<id>/workspace` marker, so
    // every bridge's existing `exec_target::parse` picks the container up
    // with no bridge-side change at all. Reused across turns: an existing
    // container is restarted rather than replaced.
    // Pump provisioning steps to the renderer while they happen. A cold
    // `docker pull` runs for minutes, and doing it silently meant the user's
    // first message simply sat there — indistinguishable from a hang. The
    // forwarder lives only for the duration of the call.
    let (setup_tx, mut setup_rx) =
        tokio::sync::mpsc::unbounded_channel::<crate::services::container::lifecycle::SetupEvent>();
    let setup_emitter = ctx.emitter.clone();
    let setup_sid = sid.clone();
    let setup_pump = tokio::spawn(async move {
        while let Some(ev) = setup_rx.recv().await {
            setup_emitter
                .emit(json!({
                    "type": "container_setup",
                    "session_id": setup_sid,
                    "step": ev.step,
                    "detail": ev.detail,
                    "pct": ev.pct,
                }))
                .await;
        }
    });
    let agent_cwd = match crate::services::container::lifecycle::ensure_ready(
        &st.auth.pool,
        session,
        &agent_cwd,
        Some(&setup_tx),
    )
    .await
    {
        Ok(Some(marker)) => {
            drop(setup_tx);
            let _ = setup_pump.await;
            ctx.emitter
                .emit(json!({ "type": "container_setup_done", "session_id": sid, "error": null }))
                .await;
            marker
        }
        Ok(None) => {
            // Host session — nothing was reported, so nothing to close out.
            drop(setup_tx);
            let _ = setup_pump.await;
            agent_cwd
        }
        Err(e) => {
            // Fail the turn with the reason. Falling through would run the
            // agent on the HOST while the user believes it is contained —
            // the single worst outcome available here.
            tracing::warn!(
                target: "fleetify::container",
                session_id = %sid,
                "container provisioning failed: {e}"
            );
            drop(setup_tx);
            let _ = setup_pump.await;
            ctx.emitter.emit(json!({ "type": "container_setup_done", "session_id": sid, "error": e.to_string() }),
            )
            .await;
            return Err(e.to_string());
        }
    };
    Ok(agent_cwd)
}
