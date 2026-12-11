//! A task dispatched to another agent, run as that agent's turn.

use super::*;

/// One task a dispatch hands to an agent, with what its run needs
/// ([`run_dispatched_task_internal`]). Every dispatch path builds one:
/// Fleet's own dispatches, the dispatch tool and Fleet Hub's batches
/// (`dispatch_exec`), and a spawned agent's first task (`spawn`). Named fields, so that no two of its strings can trade places.
pub struct DispatchRun {
    /// The session that dispatched the task. Its transcript gets the result
    /// card, and its socket the live events of the run.
    pub caller_sid: String,
    /// The session that runs the task.
    pub target: Session,
    /// What the target's agent is given: the task, with whatever context the
    /// dispatch path puts around it.
    pub task: String,
    /// The task as the result card shows it.
    pub task_for_card: String,
    /// The message that holds the task on the target, which every dispatch
    /// path stores before the run. A run that gets no turn deletes it.
    pub task_message_id: String,
    /// The model and the route layer-2 routing picked for the run.
    pub routing: crate::services::routing::persist::RoutingResolution,
    /// Who asked for the run. An agent's run is clamped again when it is
    /// admitted after its wait for a slot; the user's isn't.
    pub requester: crate::services::dispatch_exec::Requester,
}

impl DispatchRun {
    /// What [`admit_dispatch`] needs of the run.
    fn dispatched(&self) -> DispatchedTask<'_> {
        DispatchedTask {
            caller_sid: &self.caller_sid,
            target: &self.target,
            task_for_card: &self.task_for_card,
            task_message_id: &self.task_message_id,
            requester: self.requester,
        }
    }
}

/// The fields of a [`DispatchRun`] that its admission needs, and the report
/// a run that gets no turn ends with ([`admit_dispatch`]). Named, as in the
/// run, so that no two of its strings can trade places.
#[derive(Clone, Copy)]
pub(super) struct DispatchedTask<'a> {
    /// The session that dispatched the task.
    pub(super) caller_sid: &'a str,
    /// The session that runs it.
    pub(super) target: &'a Session,
    /// The task as the result card shows it.
    pub(super) task_for_card: &'a str,
    /// The message that holds the task on the target.
    pub(super) task_message_id: &'a str,
    /// Who asked for the run: an agent's run is clamped again at admission.
    pub(super) requester: crate::services::dispatch_exec::Requester,
}

/// Background task: run the target's bridge with `task` and emit a
/// `dispatch_result` to the staff session through the session runtime when
/// done (success or failure). Faithful with `_run_agent_task` minus
/// the budget gate (Phase 3) and the dispatch-chain depth check.
/// Internal alias used by `routers::internal::dispatch` so the loopback
/// MCP endpoint reuses the exact same bridge-run + result-fanout logic
/// as Fleet's own dispatch path. Same behaviour — the "staff"
/// session here is whichever agent invoked the MCP tool, and its
/// transcript receives the `dispatch_result` card.
pub(crate) async fn run_dispatched_task_internal(
    pool: sqlx::SqlitePool,
    sm: &'static crate::session_manager::SessionManager,
    rt: Arc<Supervisor>,
    run: DispatchRun,
) {
    // The MCP `dispatch_to_agent` path (a non-staff agent dispatching a
    // sub-agent) has no Fleet dispatch to ack, so unlike the staff
    // paths it never told the renderer to OPEN a sub-agent. Emit a
    // `dispatch_ack` to the CALLER now so the Tasks pane + Agent pane spin
    // up a card for this run (fed live by the dispatch_stream events below,
    // finalized by dispatch_result). `tool_card: true` tells the renderer
    // the chat already shows this via the dispatch_to_agent tool row, so it
    // creates the sub-agent task WITHOUT a duplicate "Dispatching…" chat
    // bubble.
    rt.publish(
        &run.caller_sid,
        json!({
            "type": "dispatch_ack",
            "session_id": run.caller_sid,
            "target_id": run.target.id,
            "task": run.task,
            "success": true,
            "tool_card": true,
            "message": "Dispatched",
        }),
    )
    .await;
    run_dispatched_task(pool, sm, rt, run).await
}

/// Start `run` in the background, as a turn of its target. For a dispatch
/// path that has stored the task's message on the target and set the
/// target's dispatch chain; its caller hears back through the run's result
/// card.
pub fn spawn_dispatched_task(st: &AppState, run: DispatchRun) -> tokio::task::JoinHandle<()> {
    let pool = st.auth.pool.clone();
    let sm = st.sm;
    let rt = st.session_rt.clone();
    tokio::spawn(async move {
        run_dispatched_task(pool, sm, rt, run).await;
    })
}

/// How long a dispatched run may go without a word from its agent, with no
/// prompt open, before it is taken for stuck (a hung subprocess, a lost
/// resume): the bridge is aborted and the caller gets a
/// dispatch_result(success=false, "Task timed out…"), so its pending card
/// never spins forever. Every event the agent sends starts the count again,
/// so an agent that keeps working is never cut by it.
pub(super) const DISPATCH_TIMEOUT_SECS: u64 = 12 * 60;

/// Hard cap on a dispatched run's working time (time with a prompt open
/// doesn't count), for an agent that keeps going without end, such as a tool
/// loop. It used to be [`DISPATCH_TIMEOUT_SECS`] of working time, which cut
/// agents that were still building (an API, a web app) at twelve minutes.
pub(super) const DISPATCH_MAX_WORK_SECS: u64 = 2 * 60 * 60;

/// What a dispatch's caller is told when a Stop ended the run before its
/// agent started.
pub(super) const STOPPED_BEFORE_START: &str = "The agent was stopped before the task started.";

pub(super) async fn run_dispatched_task(
    pool: sqlx::SqlitePool,
    sm: &'static crate::session_manager::SessionManager,
    rt: Arc<Supervisor>,
    run: DispatchRun,
) {
    // The caller hears back once its tasks are done: every end of the run
    // persists its `dispatch_result`, which ends the task there.
    crate::intelligence::installed().task_started(
        &run.caller_sid,
        &run.target,
        &run.task,
        &run.task_for_card,
    );
    // A Stop of the target from here on ends the run, also one that comes
    // before the run joins the session's queue.
    let stops_at_accept = crate::services::session_runtime::stops_of(&run.target.id);
    if !admit_dispatch(&pool, sm, &rt, run.dispatched()).await {
        return;
    }
    // The task's message stays on the target from here on, unless the run
    // is refused once it has its slot (`admit_after_the_wait`): it is the
    // prompt the run answers.
    let DispatchRun {
        caller_sid: staff_sid,
        target,
        task,
        task_for_card,
        task_message_id,
        routing: routing_res,
        requester,
    } = run;
    let target_id = target.id.clone();

    // Emit dispatch_progress(phase="received") to staff so the pending
    // card flips from a bare "Dispatching…" to a labeled phase
    // immediately, before the bridge spins. Auto-wake flag set when
    // the target was previously stopped/error so the renderer can
    // explain the longer-than-usual cold-start.
    let auto_woken = matches!(target.status.as_str(), "stopped" | "error" | "idle");
    rt.publish(
        &staff_sid,
        json!({
            "type": "dispatch_progress",
            "session_id": staff_sid,
            "target_id": target_id,
            "phase": "received",
            "auto_woken": auto_woken,
        }),
    )
    .await;

    // ── Pre-flight budget gate (parity with chat.py:1071-1076) ──
    // Refuse outright when the target's budget cap is exhausted, so
    // a runaway dispatch can't obliterate the limit by appending one
    // last expensive turn. Emit a dispatch_result with a clear summary
    // so the caller's pending card resolves with the real reason.
    if let Some(limit) = target.budget_limit {
        if let Some(summary) = budget_exhausted(&target) {
            tracing::warn!(
                target: "dispatch",
                session_id = %target_id,
                staff = %staff_sid,
                used = target.budget_used,
                limit = limit,
                "dispatch refused: budget exhausted",
            );
            fail_dispatch(
                &pool,
                sm,
                &rt,
                &staff_sid,
                &target,
                &task_for_card,
                &summary,
            )
            .await;
            return;
        }
    }

    // The session's turn: the run waits here for a send's turn to end, and
    // no send's turn starts while it runs. It is taken before the run reads
    // the target to get ready, so what a send changed meanwhile (a
    // compaction, the agent's mode or model) is what the run sees. Interrupt
    // and Stop end it by aborting its bridge once it has one, and the stream
    // loop below stops at once; before that, the run sees `halted` and starts
    // nothing.
    let halted = Arc::new(AtomicBool::new(false));
    let halt = Arc::new(Notify::new());
    let started: Arc<std::sync::OnceLock<AnyBridge>> = Arc::default();
    let interrupt: InterruptFn = {
        let started = Arc::clone(&started);
        let halted = Arc::clone(&halted);
        let halt = Arc::clone(&halt);
        let target_id = target_id.clone();
        Arc::new(move || {
            let started = Arc::clone(&started);
            let halted = Arc::clone(&halted);
            let halt = Arc::clone(&halt);
            let target_id = target_id.clone();
            Box::pin(async move {
                halted.store(true, Ordering::SeqCst);
                halt.notify_one();
                // A server call still waiting or running ends at once.
                crate::services::turn_scope::halt(&target_id);
                if let Some(bridge) = started.get() {
                    bridge.abort().await;
                }
            })
        })
    };
    let ext = rt.begin_external_turn(&target_id, interrupt).await;
    if ext.is_ended() || crate::services::session_runtime::stops_of(&target_id) != stops_at_accept {
        // Stopped while it waited, or before it joined the session's queue,
        // or the session takes no turn any more (archived or deleted):
        // nothing runs, and whoever stopped it set the status.
        let dispatched = DispatchedTask {
            caller_sid: &staff_sid,
            target: &target,
            task_for_card: &task_for_card,
            task_message_id: &task_message_id,
            requester,
        };
        report_dispatch_without_a_turn(&pool, sm, &rt, dispatched, STOPPED_BEFORE_START).await;
        ext.finish(TurnEnd::Completed).await;
        return;
    }
    // The turn's scope, for code outside this task (a server tool's
    // endpoint) to ask in the turn's prompts and to see Interrupt and Stop.
    // A dispatched turn's prompts are the target session's, as a window
    // turn's are: they reach every window subscribed to it (its own view and
    // the Fleet map), under the same conditions as in a window. Held to the
    // end of the run.
    let scope = crate::services::turn_scope::register(
        &target_id,
        crate::services::turn_scope::TurnAsker::Dispatched {
            rt: rt.clone(),
            book: ext.prompts(),
        },
    );
    let turn_prompts = crate::services::dispatch_prompts::TurnPrompts::default();
    let _ = turn_prompts.set(scope.scope());
    // Admission control: cap how many dispatched / spawned / delegated agent
    // CLI turns run at once, on every dispatch path (Fleet's own
    // dispatches call this directly, so a permit taken only in the MCP/spawn
    // wrapper let one staff reply start any number of CLIs). The
    // dispatch card already shows the agent as live; an over-cap one simply
    // WAITS here for a slot instead of launching its 150-400 MB CLI at once
    // and OOM-ing a low-RAM box. Held across the whole turn. The user's own
    // foreground turn (run_send_flow) is intentionally NOT gated.
    //
    // It is taken once the run holds its session's turn, so runs waiting for
    // a busy session hold no slot and can't keep a run to an idle one
    // waiting. A Stop meanwhile ends the wait, and the run then sees
    // `halted` and starts nothing.
    let _permit = tokio::select! {
        permit = crate::services::admission::acquire_agent_permit() => permit,
        () = halt.notified() => None,
    };
    // The guard admitted the run before those waits, which can be long ones:
    // it is asked again, and the turn goes on with the row as it is now.
    let dispatched = DispatchedTask {
        caller_sid: &staff_sid,
        target: &target,
        task_for_card: &task_for_card,
        task_message_id: &task_message_id,
        requester,
    };
    let Some(mut target) =
        admit_after_the_wait(&pool, sm, &rt, dispatched, guard::shared_listing(&pool)).await
    else {
        ext.finish(TurnEnd::Completed).await;
        return;
    };

    let _ = sm.update_status(&pool, &target_id, "running").await;

    // A turn after a compaction starts a conversation of its own, with the
    // summary in front, as the composer's does: the guard cleared it as one.
    let task = reseed_after_compaction(&target, task);
    // What the other agents of the project are doing goes first, as in a
    // turn of the user's (`services::project_peers`); it counts as heard
    // once the agent has the task.
    let mut peers_note = crate::services::project_peers::turn_note(&pool, &target).await;
    let task = match &peers_note {
        Some(note) => format!("{}\n\n{task}", note.text),
        None => task,
    };

    // Same worktree-aware cwd resolution as the primary chat path.
    // Dispatched tasks run inside the target's isolated worktree so a
    // staff-driven build / refactor doesn't bleed into the source repo.
    let target_cwd_host = target
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| target.project_path.clone());
    // A server session checks its server first, as the user's own turn
    // does, but asks the user nothing: a sign-in ssh needs refuses the run.
    // Its `sshrun://` marker (and its agents) live to the end of the run.
    let mut remote_turn: Option<RemoteTurn> = None;
    if target.runs_on_server() {
        let prepared = match crate::services::remote::RemoteManager::global() {
            Some(mgr) => prepare(&pool, &mgr, &mut target, false, Some(scope.scope())).await,
            None => Err(Box::new(not_ready_refusal(&target))),
        };
        match prepared {
            Ok(Some(prepared)) => remote_turn = Some(prepared),
            Err(r) if r.reason == STOPPED || halted.load(Ordering::SeqCst) => {
                let dispatched = DispatchedTask {
                    caller_sid: &staff_sid,
                    target: &target,
                    task_for_card: &task_for_card,
                    task_message_id: &task_message_id,
                    requester,
                };
                report_dispatch_without_a_turn(&pool, sm, &rt, dispatched, STOPPED_BEFORE_START)
                    .await;
                ext.finish(TurnEnd::Completed).await;
                return;
            }
            refused => {
                let r = match refused {
                    Err(r) => *r,
                    _ => not_ready_refusal(&target),
                };
                // The target's own view shows the card that fixes it.
                rt.publish(&target_id, refusal_frame(&target_id, &r)).await;
                fail_dispatch(
                    &pool,
                    sm,
                    &rt,
                    &staff_sid,
                    &target,
                    &task_for_card,
                    &r.message,
                )
                .await;
                ext.finish(TurnEnd::Failed {
                    stage: FailStage::Preparing,
                    reason: r.message,
                })
                .await;
                return;
            }
        }
    }
    let on_server = remote_turn.is_some();
    // A container session runs in its container on every path. Only
    // `ensure_ready` turns its host folder into the `docker://` marker the
    // bridges choose their exec target from, and only the user's own turn
    // called it, so a dispatched turn ran the agent on the host.
    let target_cwd = match &remote_turn {
        Some(prepared) => Ok(Some(prepared.marker.clone())),
        None => {
            crate::services::container::lifecycle::ensure_ready(
                &pool,
                &target,
                &target_cwd_host,
                None,
            )
            .await
        }
    };
    let target_cwd = match target_cwd {
        Ok(Some(marker)) => marker,
        Ok(None) => target_cwd_host,
        Err(e) => {
            tracing::warn!(
                target: "fleetify::container",
                session_id = %target_id,
                "dispatch: container provisioning failed: {e}"
            );
            let summary = format!("The agent's container couldn't be started: {e}");
            fail_dispatch(
                &pool,
                sm,
                &rt,
                &staff_sid,
                &target,
                &task_for_card,
                &summary,
            )
            .await;
            ext.finish(TurnEnd::Failed {
                stage: FailStage::Container,
                reason: summary,
            })
            .await;
            return;
        }
    };
    // The servers attached to the target, as the user's own turn gets them.
    // A server tool that must ask waits in the target's prompts, through the
    // turn's scope, like any other dispatched prompt. Told without what the
    // probes found: the connections' manager isn't at hand here.
    let target_in_container = matches!(
        crate::services::exec_target::parse(&target_cwd),
        crate::services::exec_target::ExecTarget::Container { .. }
    );
    let servers = TurnServers::read(&pool, None, &target, target_in_container).await;
    // A dispatched turn's prompts are the target session's, as a window
    // turn's are: they reach every window subscribed to it (its own view and
    // the Fleet map), under the same conditions as in a window.
    let ask = |source| {
        waits_on_user(
            &target_id,
            crate::services::dispatch_prompts::handler(&target_id, &turn_prompts, source),
        )
    };
    // The permission endpoint finds a dispatched Claude turn's handler while
    // this lives: from here, where the run holds the session's turn, until
    // just before it lets go of it, so it never takes the place of another
    // turn's handler.
    let (any_bridge, claude_prompts) =
        match dispatched_turn_bridge(&target, &target_cwd, &turn_prompts, &servers, ask) {
            Ok(built) => built,
            Err(summary) => {
                fail_dispatch(
                    &pool,
                    sm,
                    &rt,
                    &staff_sid,
                    &target,
                    &task_for_card,
                    &summary,
                )
                .await;
                ext.finish(TurnEnd::Failed {
                    stage: FailStage::Preparing,
                    reason: summary,
                })
                .await;
                return;
            }
        };

    // Phase 2: starting — bridge is about to spawn. Auto-woken flag
    // surfaces in the staff card so the renderer can show a "waking
    // up…" subtitle on previously-stopped agents.
    rt.publish(
        &staff_sid,
        json!({
            "type": "dispatch_progress",
            "session_id": staff_sid,
            "target_id": target_id,
            "phase": "starting",
            "auto_woken": auto_woken,
        }),
    )
    .await;

    // Routing-aware bridge context: when the orchestrator picked a tier
    // for this dispatch, `routing_res.model` is non-empty and
    // base_url/headers carry any active proxy gateway. When routing was
    // disabled or pass-through, all three collapse to the bridge's own
    // defaults (model = target.model_name, direct provider URLs).
    // Multi-account: resolve the target session's account → subprocess env +
    // HOME (for antigravity's disk reads).
    let account_env = crate::services::accounts::resolve_env(
        &pool,
        &target.tool,
        target.account_id.as_deref(),
        target.user_id.as_deref().unwrap_or(""),
    )
    .await;
    let home_override =
        crate::services::accounts::resolve_home(&pool, target.account_id.as_deref()).await;
    // A server session uses no router: its agent talks to its provider from
    // the server.
    let bridge_ctx = crate::bridges::BridgeContext {
        base_url_override: routing_res.base_url_override.clone().filter(|_| !on_server),
        extra_headers: if on_server {
            Default::default()
        } else {
            routing_res.extra_headers.clone()
        },
        model_override: if routing_res.model.is_empty() {
            None
        } else {
            Some(routing_res.model.clone())
        },
        home_override,
        account_env,
        account_id: target.account_id.clone(),
        container_mount_credentials: mounts_credentials(&target),
    };
    tracing::info!(
        target: "fleetify::routing::dispatch",
        staff_session = %staff_sid,
        target_session = %target_id,
        flow = "agent-dispatch",
        model = %routing_res.model,
        base_url_override = ?bridge_ctx.base_url_override,
        proxy_header_count = bridge_ctx.extra_headers.len(),
        "routing decision applied to dispatched bridge context"
    );
    // Interrupt and Stop abort this bridge from here on. One that came while
    // the run got ready ends it before the agent starts.
    let _ = started.set(any_bridge.clone());
    if halted.load(Ordering::SeqCst) {
        let dispatched = DispatchedTask {
            caller_sid: &staff_sid,
            target: &target,
            task_for_card: &task_for_card,
            task_message_id: &task_message_id,
            requester,
        };
        report_dispatch_without_a_turn(&pool, sm, &rt, dispatched, STOPPED_BEFORE_START).await;
        drop(claude_prompts);
        ext.finish(TurnEnd::Completed).await;
        return;
    }
    // The target's turn is measured from here, as the task goes to its agent (services::metrics).
    let turn = metrics::live::begin(metrics::meter::TurnMeter::start(
        &target_id,
        &target.tool,
        Some(routing_res.model.clone())
            .filter(|m| !m.is_empty())
            .or_else(|| target.model_name.clone()),
    ));
    let task_for_agent = servers.announced(sm, &target_id, &target.tool, task.clone());
    let mut rx = match any_bridge.send_message(&task_for_agent, bridge_ctx).await {
        Ok(rx) => {
            // One that came while the agent started may have found nothing
            // to abort yet.
            if halted.load(Ordering::SeqCst) {
                any_bridge.abort().await;
            }
            consume_reseed(&pool, &target).await;
            rx
        }
        Err(e) => {
            turn.fail(format!("Bridge failed to start: {e}"));
            metrics::record::save(&pool, &turn.finish()).await;
            guard::end_turn(&pool, sm, &target_id, "error").await;
            let summary = format!("Bridge failed to start: {e}");
            persist_dispatch_result(
                &pool,
                &staff_sid,
                &target_id,
                Some(&target.title),
                &task_for_card,
                false,
                &summary,
            )
            .await;
            sm.clear_dispatch_chain(&target_id);
            rt.publish(
                &staff_sid,
                json!({
                    "type": "dispatch_result",
                    "session_id": staff_sid,
                    "target_id": target_id,
                    "target_name": target.title,
                    "task": task_for_card,
                    "success": false,
                    "summary": summary,
                    "project_path": target.project_path,
                }),
            )
            .await;
            drop(claude_prompts);
            ext.finish(TurnEnd::Failed {
                stage: FailStage::Agent,
                reason: summary,
            })
            .await;
            return;
        }
    };

    // Accumulate target assistant content. Same loop shape as the
    // primary run_send_flow but without the live WS forwarding to a
    // staff turn — the target's own viewers (if any) get updates
    // through the session runtime, which every connection that follows
    // the target forwards.
    let mut content: Vec<Value> = Vec::new();
    let mut usage = Value::Null;
    let mut cost_usd = 0.0_f64;
    let mut model_name: Option<String> = target.model_name.clone();
    let mut summary_text = String::new();
    let mut new_claude_sid: Option<String> = None;
    // Last bridge-level error seen on the stream. A bridge that dies on
    // start-up emits Error + Status(done) and closes — without tracking
    // this, the run used to resolve as success=true with an empty summary
    // (the silent-failure that hid "<agent> start-up failed: …" entirely).
    let mut bridge_error: Option<String> = None;

    // Stream-loss-on-session-switch fix (same as run_send_flow): insert
    // a placeholder assistant row on the TARGET session now, UPDATE it
    // throttled as the stream progresses, finalize at the end. Lets
    // the target's chat-view show partial progress on remount.
    let assistant_msg_id = insert_placeholder(&pool, &target_id).await;
    turn.set_message(&assistant_msg_id);
    let mut partial = PartialPersist::start();

    // Two limits on the stream loop, neither counting time spent waiting
    // for approval: the agent's silence (DISPATCH_TIMEOUT_SECS since its
    // last event) and the run's working time (DISPATCH_MAX_WORK_SECS). On
    // either we abort the bridge (releasing the subprocess), persist a
    // failure card, live-push to the caller WS, and bail out with whatever
    // partial content already accumulated.
    let bridge_for_abort = any_bridge.clone();
    let mut running_emitted = false;
    let mut silent = false;
    let waits = scope.waits();
    let stream_result = crate::services::turn_scope::within_budget(
        std::time::Duration::from_secs(DISPATCH_MAX_WORK_SECS),
        &waits,
        async {
            loop {
                // An Interrupt or a Stop ends the run here, whether or not
                // the aborted bridge still has something to say; so does an
                // agent that has said nothing for DISPATCH_TIMEOUT_SECS.
                let ev = tokio::select! {
                    ev = rx.recv() => ev,
                    () = halt.notified() => None,
                    () = crate::services::turn_scope::quiet_for(
                        &waits,
                        std::time::Duration::from_secs(DISPATCH_TIMEOUT_SECS),
                    ) => {
                        silent = true;
                        None
                    }
                };
                let Some(ev) = ev else {
                    break;
                };
                turn.observe(&ev);
                // First real event from the bridge → flip the pending
                // card's phase badge to "running" so the user knows
                // the agent is actively producing output.
                if !running_emitted {
                    running_emitted = true;
                    rt.publish(
                        &staff_sid,
                        json!({
                            "type": "dispatch_progress",
                            "session_id": staff_sid,
                            "target_id": target_id,
                            "phase": "running",
                        }),
                    )
                    .await;
                }

                // Mirror the target's stream live to any viewer of
                // that session's chat — dispatching to a visible
                // agent updates its own bubble in real time, just
                // like a user-initiated send.

                // Same AuthRequired intercept as the main per-session
                // forwarder: open the browser and flip opened_in_browser
                // so the renderer's info card reflects the actual outcome.
                let ev = if let BridgeEvent::AuthRequired {
                    provider,
                    url,
                    opened_in_browser: _,
                } = &ev
                {
                    let opened = open_auth_url(provider, url);
                    BridgeEvent::AuthRequired {
                        provider: provider.clone(),
                        url: url.clone(),
                        opened_in_browser: opened,
                    }
                } else {
                    ev
                };

                // On a server, a sign-in the agent asks for is the server's
                // sign-in card, and an error once the connection is down is
                // the lost-connection line; the run's summary says the same.
                let rewritten = if on_server {
                    rewrite(&target_id, &ev).await
                } else {
                    None
                };
                let rewritten_text = rewritten.as_ref().and_then(|frame| {
                    frame
                        .get("error")
                        .or_else(|| frame.get("message"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                let payload = match rewritten {
                    Some(frame) => frame,
                    None => {
                        let mut payload = ev.to_json();
                        if let Value::Object(ref mut m) = payload {
                            m.insert("session_id".into(), json!(target_id));
                        }
                        payload
                    }
                };
                rt.publish(&target_id, payload).await;

                // Mirror high-signal events to the STAFF session as
                // `dispatch_stream` so the pending card surfaces a
                // live preview of what the target agent is doing
                // (faithful with chat.py's dispatch_stream emit).
                if let Some(frame) = dispatch_stream_frame(&staff_sid, &target_id, &ev) {
                    rt.publish(&staff_sid, frame).await;
                }

                // The agent answers: it had the prompt, and the note in front of it.
                if matches!(
                    ev,
                    BridgeEvent::MessageDelta { .. }
                        | BridgeEvent::Thinking { .. }
                        | BridgeEvent::ToolStart { .. }
                ) {
                    if let Some(note) = peers_note.take() {
                        note.delivered();
                    }
                }
                match &ev {
                    BridgeEvent::Init {
                        claude_session_id,
                        model,
                        ..
                    } => {
                        if claude_session_id.is_some() {
                            new_claude_sid = claude_session_id.clone();
                        }
                        if model != "unknown" {
                            model_name = Some(model.clone());
                        }
                    }
                    BridgeEvent::MessageDelta { text } => {
                        summary_text.push_str(text);
                        push_text(&mut content, "text", text);
                    }
                    BridgeEvent::Thinking { text } => push_text(&mut content, "thinking", text),
                    BridgeEvent::ToolStart {
                        tool_id,
                        name,
                        input,
                    } => {
                        content.push(json!({"type":"tool_use","tool_id":tool_id,
                            "tool_name":name,"input":input}));
                    }
                    BridgeEvent::ToolUpdate { tool_id, input } => {
                        for b in content.iter_mut().rev() {
                            if b.get("type").and_then(|x| x.as_str()) == Some("tool_use")
                                && b.get("tool_id").and_then(|x| x.as_str())
                                    == Some(tool_id.as_str())
                            {
                                b["input"] = input.clone();
                                break;
                            }
                        }
                    }
                    BridgeEvent::ToolEnd {
                        tool_id,
                        output,
                        is_error,
                    } => {
                        content.push(json!({"type":"tool_result","tool_id":tool_id,
                            "output":output,"is_error":is_error}));
                        // In the ledger like a tool of the user's own
                        // turns, so the target's other tabs and the other
                        // agents of its project see what the task did.
                        crate::services::activity_logger::record_tool_end(
                            &pool,
                            &target_id,
                            &target.project_path,
                            &content,
                            tool_id,
                            output,
                            *is_error,
                        )
                        .await;
                    }
                    BridgeEvent::Cost {
                        usage: u,
                        cost_usd: c,
                        model,
                    } => {
                        usage = u.clone();
                        cost_usd = *c;
                        if model != "unknown" {
                            model_name = Some(model.clone());
                        }
                    }
                    BridgeEvent::Error { error } => {
                        tracing::error!(
                            target: "dispatch",
                            session_id = %target_id,
                            staff = %staff_sid,
                            error = %error,
                            "dispatched bridge reported an error"
                        );
                        bridge_error = Some(error.clone());
                    }
                    // A sign-in card ends the turn without an `Error`; the
                    // task never ran, so the run must not read as a success.
                    BridgeEvent::LoginRequired { provider, detail } => {
                        bridge_error = Some(detail.clone().unwrap_or_else(|| {
                            format!("{provider} needs a sign-in before it can run this task.")
                        }));
                    }
                    // Terminal event of the per-turn protocol. Daemon/ACP
                    // bridges (Codex, OpenCode, Grok, Antigravity)
                    // never close their `rx` on their own — the JSON-RPC
                    // client keeps a notification handler that retains a
                    // `tx.clone()` for the life of the bridge. Without this
                    // break the dispatched run ignores the agent's completion
                    // and waits out the silence limit (DISPATCH_TIMEOUT_SECS),
                    // so the staff "Dispatching…" card hangs ~12 min and then resolves as a
                    // FALSE failure even though the agent already finished and
                    // produced its answer. Mirrors the identical guard in
                    // `run_send_flow` (the primary chat loop).
                    BridgeEvent::Status { status } if status == "done" => break,
                    _ => {}
                }
                if let Some(text) = rewritten_text {
                    bridge_error = Some(text);
                }

                // Throttled mid-stream persist so the dispatched
                // agent's chat-view shows partial progress on remount.
                // Same shape as run_send_flow.
                partial
                    .maybe_persist(&pool, &assistant_msg_id, &content, &model_name)
                    .await;
            }
        },
    )
    .await;
    // Ran out of working time (the cap) or went silent (the timeout).
    let capped = stream_result.is_err();
    let timed_out = capped || silent;
    if timed_out {
        turn.time_out();
    }
    // The turn ended with its stream (or a time limit): what follows is the app's work.
    let measured = turn.finish();
    if timed_out {
        bridge_for_abort.abort().await;
        tracing::warn!(
            target: "dispatch",
            session_id = %target_id,
            staff = %staff_sid,
            silent,
            secs = if silent { DISPATCH_TIMEOUT_SECS } else { DISPATCH_MAX_WORK_SECS },
            "dispatched task timed out — aborting bridge"
        );
    }
    // The cap's reason travels as the run's error: the timeout's own message
    // (`dispatch_outcome`) speaks of the silence.
    if capped {
        bridge_error = Some(format!(
            "The task ran for {} hours, the longest a task may run, so the agent was stopped.",
            DISPATCH_MAX_WORK_SECS / 3600
        ));
    }

    // Finalize the placeholder assistant row we INSERTed before the
    // stream loop. Empty content with a bridge error → persist the error
    // into the target's transcript so opening the session explains what
    // happened (previously the placeholder was silently deleted and the
    // session showed a lone user message with no trace of the failure).
    // Empty content with no error (immediate abort) drops the placeholder
    // so the transcript stays clean.
    if content.is_empty() {
        if let Some(err) = &bridge_error {
            let _ = sqlx::query("UPDATE messages SET content = ?, timestamp = ? WHERE id = ?")
                .bind(
                    json!([{ "type": "text", "text": format!("⚠️ Agent failed to start: {err}") }])
                        .to_string(),
                )
                .bind(chrono::Utc::now().to_rfc3339())
                .bind(&assistant_msg_id)
                .execute(&pool)
                .await;
        } else {
            delete_placeholder(&pool, &assistant_msg_id).await;
        }
    } else {
        // Logged under the same "persist" target as the chat path, so p95
        // turn size spans both user-facing and agent-to-agent turns.
        persist_final(
            &pool,
            &assistant_msg_id,
            content,
            &model_name,
            &usage,
            cost_usd,
            "dispatch",
        )
        .await;
    }
    // After the message it measured, which its derived row is keyed by (`metrics::derive`).
    metrics::record::save(&pool, &measured).await;
    if let Some(cs) = new_claude_sid {
        if target.claude_session_id.as_deref() != Some(cs.as_str()) {
            // A terminal-linked session keeps the id it has.
            store_reported_upstream(&pool, &target_id, &cs).await;
        }
    }
    if cost_usd > 0.0 {
        add_to_budget(&pool, &target_id, cost_usd).await;
        // With the dispatch's routing decision, so analytics can join the
        // cost back to the decision that picked the (agent, model).
        emit_cost_telemetry(
            &target_id,
            model_name.clone().unwrap_or_else(|| "unknown".into()),
            TokenCounts::of(&usage),
            cost_usd,
            chrono::Utc::now(),
            routing_res.decision_id.clone(),
        );
    }
    let halted = halted.load(Ordering::SeqCst);
    if halted {
        // Whoever ended the turn sets the status: `stopped` after a Stop,
        // `idle` after an Interrupt. Writing one here could put `idle` over
        // `stopped`. The mirror still moves past the turn.
        if let Err(e) = cli_sessions::importer::advance_to_end(&pool, &target_id).await {
            tracing::warn!(
                session = %target_id,
                "could not move the mirror past a stopped dispatched turn: {e:#}"
            );
        }
    } else {
        let final_status = if timed_out || bridge_error.is_some() {
            "error"
        } else {
            "idle"
        };
        guard::end_turn(&pool, sm, &target_id, final_status).await;
    }

    // Result card on staff side: trim the summary so it fits the
    // inline card. Long agent runs get a "…" cutoff. Timeout and
    // bridge-error paths emit failure summaries so the staff card
    // resolves with the real reason instead of a hollow success —
    // a start-up failure must never read as "✓ done".
    let (success, preview) =
        dispatch_outcome(halted, silent, bridge_error.as_deref(), &summary_text);
    // The card shows the run's start; the caller's report gets its end.
    if success {
        crate::intelligence::installed().task_reported(&staff_sid, &target_id, &summary_text);
    }
    persist_dispatch_result_with_path(
        &pool,
        &staff_sid,
        &target_id,
        Some(&target.title),
        &task_for_card,
        success,
        &preview,
        Some(&target.project_path),
    )
    .await;
    // Always clear the target's ancestry chain when its run ends
    // (success, timeout, or error). Without this, a re-dispatched
    // session would inherit stale ancestry from a prior run and
    // could trip the cycle-detection check spuriously.
    sm.clear_dispatch_chain(&target_id);
    // Live push to the caller WS so the pending card resolves
    // immediately. Persistence above is the on-reload backstop;
    // this is the live UX. `target_name` + `project_path` let the
    // renderer's DispatchResultCard render correctly even before the
    // sessions list has hydrated (e.g. fresh cold-start race).
    rt.publish(
        &staff_sid,
        json!({
            "type": "dispatch_result",
            "session_id": staff_sid,
            "target_id": target_id,
            "target_name": target.title,
            "task": task_for_card,
            "success": success,
            "summary": preview,
            "project_path": target.project_path,
        }),
    )
    .await;
    drop(claude_prompts);
    ext.finish(TurnEnd::Completed).await;
}
