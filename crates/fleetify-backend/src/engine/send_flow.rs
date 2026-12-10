//! The user's turn: build the bridge, stream the reply, persist it.

use super::*;

/// One turn of `session`, run by [`run_send_exchange`]: stores the user's
/// message under `command_id`, builds the agent's bridge, relays its stream
/// through the turn's emitter and persists the answer. Every frame goes out
/// through `ctx`, so the turn reaches whichever windows follow the session,
/// and none of them owns it.
///
/// A staff turn that asks for agent histories with `[[READ_AGENT:…]]`
/// returns them, while `history_rounds` is above zero, for the follow-up
/// turn that answers with them. Its last events (`cost`, `status: done`)
/// then carry `continues: true`, so the renderer keeps the exchange
/// streaming, and the row it stored its answer in is added to `replayed`.
/// The turn's notes name the rows in `replayed`, so a window that attaches
/// mid-exchange leaves them out of the transcript it loads: the turn's
/// replayed frames show them.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_send_flow(
    st: AppState,
    ctx: TurnContext,
    bridges: Arc<Mutex<HashMap<String, AnyBridge>>>,
    session: Session,
    user_text: String,
    command_id: String,
    history_rounds: u32,
    replayed: &mut Vec<String>,
) -> (TurnEnd, Option<FollowUp>) {
    let sid = session.id.clone();
    let mut session = session;
    // What was noted for this send when it was queued (a message from
    // another agent, or the user's own), taken now whether or not the turn
    // runs: a send refused below starts none.
    let note = crate::services::agent_messages::take_note(&command_id);

    // A send that gets no turn stores nothing, and the status stays as it
    // is (`admit_send`).
    match admit_send(&st.auth.pool, st.sm, &session, &user_text).await {
        Admission::Turn => {}
        Admission::Refused(event) => {
            ctx.emitter.emit(event).await;
            return (TurnEnd::Completed, None);
        }
        Admission::Dropped => return (TurnEnd::Completed, None),
    }

    // Hidden side-channel markers (parity): auto-intro / enhance are not
    // persisted; compaction app-owned path is Phase 3 (we still strip it).
    // `[fleet:resume]` re-sends a prompt whose turn stopped at a sign-in card
    // (`LoginRequired`): its user row is already saved, so it isn't again.
    // The app's own hidden turns (an auto-intro, an enhance) do no work in
    // the project, so they get no note of the other agents. A re-send after
    // a sign-in, also unstored, is the user's request and gets it.
    let hidden_work =
        user_text.starts_with(AUTO_INTRO_MARKER) || user_text.starts_with(ENHANCE_MARKER);
    let (mut text, persist_user) = unwrap_hidden_markers(user_text);
    // The follow-ups with agent histories and with the reports of the agents
    // the session gave work to are stored with their marker, for the
    // renderer to show as one line; the agent gets them without. So is a
    // message from another agent, which the renderer shows as that agent's.
    let stored_text = text.clone();
    for marker in [
        AGENT_HISTORY_MARKER,
        AGENT_RESULTS_MARKER,
        AGENT_MESSAGE_MARKER,
    ] {
        if let Some(rest) = text.strip_prefix(marker) {
            text = rest.trim_start_matches('\n').to_string();
        }
    }
    if text.starts_with(COMPACTION_MARKER) {
        // App-owned compactor — manual /compact. Streams status → progress* →
        // done through the emitter, then short-circuits BEFORE forwarding to the
        // bridge.
        let command = crate::services::compactor::parse_compaction_command(&text);
        run_compaction(&st, &ctx.emitter, &session, &command, "manual").await;
        let _ = st.sm.update_status(&st.auth.pool, &sid, "idle").await;
        return (TurnEnd::Completed, None);
    }

    // ── Auto-compaction gate ── (`compact_if_full`)
    let (st_ref, emitter_ref) = (&st, &ctx.emitter);
    let compact = move |copy: Session| async move {
        run_compaction(st_ref, emitter_ref, &copy, "/compact", "auto").await;
    };
    match compact_if_full(
        &st.auth.pool,
        st.sm,
        &mut session,
        compact,
        guard::shared_listing(&st.auth.pool),
    )
    .await
    {
        Admission::Turn => {}
        Admission::Refused(event) => {
            ctx.emitter.emit(event).await;
            return (TurnEnd::Completed, None);
        }
        Admission::Dropped => return (TurnEnd::Completed, None),
    }

    // A user's message is not read for directives: it carries agent-chosen
    // text (the session titles in Fleet's status block), so a directive in it
    // could be an agent's.

    // The turn starts here. A message from another agent is checked again:
    // its sender, or this session, may have changed while it waited. Refused,
    // it stores nothing and shows nothing, as a send `admit_send` drops. A
    // turn of the user's own message starts the agents' count over.
    let agent_message = stored_text.starts_with(AGENT_MESSAGE_MARKER);
    if let Err(why) =
        crate::services::agent_messages::turn_starts(&st.auth.pool, &session, note, &stored_text)
            .await
    {
        tracing::warn!(
            target: "fleet-backend",
            session_id = %sid,
            "agent message refused at its turn: {why}"
        );
        return (TurnEnd::Completed, None);
    }
    if agent_message {
        // Nobody typed it here: the chat shows it as that agent's, and
        // replays it so to a window that attaches mid-turn.
        replayed.push(command_id.clone());
        ctx.emitter
            .emit(json!({
                "type": "agent_message_injected",
                "session_id": sid,
                "message_id": command_id,
                "text": stored_text,
            }))
            .await;
    }

    if persist_user {
        // Under the send's own ID, so a retried send stores it once.
        let _ = sqlx::query(
            "INSERT OR IGNORE INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES (?,?,?,?,0.0,?)",
        )
        .bind(&command_id)
        .bind(&sid)
        .bind("user")
        .bind(json!([{"type":"text","text":stored_text}]).to_string())
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&st.auth.pool)
        .await;
    }

    let _ = st.sm.update_status(&st.auth.pool, &sid, "running").await;

    // ── Provider routing, resolved BEFORE the bridge is built ── (`route_turn`)
    let resolution = route_turn(&st, &ctx, &mut session, &text).await;

    // ── Reseed after /compact ── (`reseed_after_compaction`)
    let text = reseed_after_compaction(&session, text);

    // A session on a server checks the server first and gets its turn's
    // `sshrun://` marker, which it holds (with its agents) to the end of
    // this function. It never falls back to running here.
    let mut remote_turn: Option<RemoteTurn> = None;
    let agent_cwd = if session.runs_on_server() {
        let scope = crate::services::turn_scope::current(&sid);
        let prepared = match prepare(&st.auth.pool, &st.remote, &mut session, true, scope).await {
            Ok(Some(prepared)) => Ok(prepared),
            Ok(None) => Err(not_ready_refusal(&session)),
            Err(r) => Err(*r),
        };
        match prepared {
            Ok(prepared) => {
                let marker = prepared.marker.clone();
                remote_turn = Some(prepared);
                marker
            }
            // Stopped while it got ready: the turn just ends.
            Err(r) if r.reason == STOPPED || ctx.is_interrupted() => {
                ctx.emitter
                    .emit(json!({"type":"status","status":"done"}))
                    .await;
                guard::end_turn(&st.auth.pool, st.sm, &sid, "idle").await;
                return (TurnEnd::Completed, None);
            }
            Err(r) => return fail_turn_refused(&st, &ctx, &sid, &r).await,
        }
    } else {
        match user_turn_cwd(&st, &ctx, &session).await {
            Ok(cwd) => cwd,
            Err(e) => {
                return fail_turn(&st, &ctx, &sid, FailStage::Container, e.clone(), e).await;
            }
        }
    };
    let on_server = remote_turn.is_some();
    // A container's agent keeps its own login, so what it says about signing
    // in doesn't describe this machine's (see the sign-in verdict below).
    let in_container = matches!(
        crate::services::exec_target::parse(&agent_cwd),
        crate::services::exec_target::ExecTarget::Container { .. }
    );
    // The servers attached to this session, read once per turn. A CLI
    // bridge's own ask about one of their tools follows the one-asker rule
    // (R48): `TurnServers::rule` wraps its permission handler. Claude's asks
    // arrive over `fleet_permission`, which applies the rule itself. The
    // bridges that take MCP get each server as a `server_<slug>` entry
    // (Antigravity keeps one MCP list for every session, and Pi has none).
    let servers = TurnServers::read(&st.auth.pool, Some(&st.remote), &session, in_container).await;
    let any_bridge = match user_turn_bridge(&st, &ctx, &session, &agent_cwd, &servers).await {
        Ok(b) => b,
        Err(r) => {
            return fail_turn(&st, &ctx, &sid, FailStage::Preparing, r.error, r.reason).await;
        }
    };
    bridges.lock().await.insert(sid.clone(), any_bridge.clone());

    // Recall: context from earlier work goes before the user's message,
    // when there is any.
    let project_for_recall = if session.project_path.is_empty() {
        None
    } else {
        Some(session.project_path.as_str())
    };
    let effective_text = if let Some(ctx) = st
        .intelligence
        .recall_context(
            &st.auth.pool,
            &text,
            &sid,
            project_for_recall,
            session.user_id.as_deref(),
        )
        .await
    {
        format!("{ctx}\n\n{text}")
    } else {
        text.clone()
    };
    // The servers attached to the session are announced once, in front of
    // the prompt (for the agents that hear of them in the message).
    let effective_text = servers.announced(st.sm, &sid, &session.tool, effective_text);
    // What the other agents of the project are doing goes first
    // (`services::project_peers`); it counts as heard once the agent has
    // the prompt.
    // A slash command (Codex's `/review`) must reach the agent as typed.
    let mut peers_note = if hidden_work || is_slash_command(&text) {
        None
    } else {
        crate::services::project_peers::turn_note(&st.auth.pool, &session).await
    };
    let effective_text = match &peers_note {
        Some(note) => format!("{}\n\n{effective_text}", note.text),
        None => effective_text,
    };

    // ── Provider routing per turn ── (`user_turn_bridge_context`)
    let (mut bridge_ctx, login_account_id) =
        user_turn_bridge_context(&st, &session, &resolution).await;
    if on_server {
        // A server session uses no router: its agent talks to its provider
        // from the server.
        bridge_ctx.base_url_override = None;
        bridge_ctx.extra_headers.clear();
    }
    let decision_id_opt = resolution.decision_id.clone();

    // Interrupt or Stop may have come while the turn was preparing (a
    // container pull, a slow routing call): the agent never starts.
    if ctx.is_interrupted() {
        ctx.emitter
            .emit(json!({"type":"status","status":"done"}))
            .await;
        guard::end_turn(&st.auth.pool, st.sm, &sid, "idle").await;
        return (TurnEnd::Completed, None);
    }
    // The turn is measured from here, as the request goes to the agent (services::metrics).
    let turn = metrics::live::begin(metrics::meter::TurnMeter::start(
        &sid,
        &session.tool,
        Some(resolution.model.clone())
            .filter(|m| !m.is_empty())
            .or_else(|| session.model_name.clone()),
    ));
    let mut rx = match any_bridge.send_message(&effective_text, bridge_ctx).await {
        Ok(rx) => {
            // Interrupt or Stop may have come while the agent started, and
            // its abort found nothing running yet: the turn stops it now.
            if ctx.is_interrupted() {
                any_bridge.abort().await;
            }
            rx
        }
        Err(e) => {
            // On a server whose connection dropped: the lost-connection
            // line, not ssh's words.
            let lost = if on_server {
                lost_connection_message(&sid).await
            } else {
                None
            };
            let shown = lost.unwrap_or_else(|| format!("spawn failed: {e}"));
            ctx.emitter
                .emit(json!({"type":"error","session_id":sid,"error":shown}))
                .await;
            turn.fail(format!("spawn failed: {e}"));
            metrics::record::save(&st.auth.pool, &turn.finish()).await;
            guard::end_turn(&st.auth.pool, st.sm, &sid, "idle").await;
            return (
                TurnEnd::Failed {
                    stage: FailStage::Agent,
                    reason: format!("spawn failed: {e}"),
                },
                None,
            );
        }
    };
    ctx.mark_running().await;
    consume_reseed(&st.auth.pool, &session).await;

    let mut content: Vec<Value> = Vec::new();
    let mut usage = Value::Null;
    let mut cost_usd = 0.0_f64;
    let mut model_name: Option<String> = session.model_name.clone();
    let mut new_claude_sid: Option<String> = None;

    // ── Stream-loss-on-session-switch fix ──
    // Insert a placeholder assistant message NOW + UPDATE its content
    // on a throttled cadence as the bridge streams. When the user
    // navigates away mid-stream and re-opens the session, chat-view's
    // /messages fetch surfaces the partial content + the
    // session.status='running' makes the renderer show the Thinking
    // indicator. Without this, the assistant message only appears at
    // the END of the stream, and partial-progress is invisible after
    // a remount.
    let assistant_msg_id = insert_placeholder(&st.auth.pool, &sid).await;
    // A window that attaches mid-turn learns which row the turn writes to,
    // and in a follow-up with agent histories, which rows the exchange's
    // earlier turns stored.
    let meta = if replayed.is_empty() {
        json!({"assistant_message_id": assistant_msg_id})
    } else {
        json!({"assistant_message_id": assistant_msg_id, "exchange_message_ids": replayed})
    };
    ctx.set_meta(meta).await;
    turn.set_message(&assistant_msg_id);
    let mut partial = PartialPersist::start();

    // What this turn shows about the agent's sign-in (see below the loop).
    let mut turn_sign_in: Option<bool> = None;
    // Fleet's turns are read for directives once they end (below).
    let is_staff_turn = session.is_fleet();

    while let Some(ev) = rx.recv().await {
        // Intercept AuthRequired before serialization: try to open the URL
        // in the OS default browser and flip opened_in_browser to true on
        // success so the renderer's info card knows the browser was launched.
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
        turn_sign_in = crate::bridges::turn_sign_in(turn_sign_in, &ev);
        turn.observe(&ev);

        // The agentic loop's own permission gate: the question goes into the
        // session's prompts, whichever window answers it, and the answer
        // goes back to the gate. The raw frame isn't sent as well.
        if let (
            BridgeEvent::PermissionRequest {
                call_id,
                tool_name,
                input,
            },
            AnyBridge::Agentic(runner),
        ) = (&ev, &any_bridge)
        {
            let runner = Arc::clone(runner);
            let call = call_id.clone();
            let mut fields = serde_json::Map::new();
            fields.insert("input".into(), input.clone());
            let mut subject = input.clone();
            // A server tool's call: the card names the server, and, as at
            // the server's endpoint, every call asks. "Always allow" isn't
            // offered, and the nonce keeps a decision remembered from before
            // a crash from answering it.
            let server = runner
                .remote
                .as_ref()
                .and_then(|remote| remote.resolve(tool_name))
                .map(|(server, _)| crate::bridges::permission::ServerLabel::from(server));
            if let Some(label) = server {
                subject = json!({
                    "connection_id": label.connection_id,
                    "input": input,
                    "nonce": uuid::Uuid::new_v4().to_string(),
                });
                fields.insert(
                    "server".into(),
                    serde_json::to_value(&label).unwrap_or(Value::Null),
                );
                fields.insert("can_always_allow".into(), Value::Bool(false));
            }
            ctx.prompts
                .adopt(
                    PromptSpec {
                        wire_type: "permission_request".into(),
                        id: Some(call_id.clone()),
                        tool_name: tool_name.clone(),
                        fields,
                        subject,
                        auto_key: None,
                    },
                    Box::new(move |answer| {
                        let approved = answer.is_some_and(|a| a["approved"] == true);
                        runner.resolve_permission(&call, approved);
                    }),
                )
                .await;
            continue;
        }

        // On a server, a sign-in the agent asks for is the server's sign-in
        // card, and an error once the connection is down is the
        // lost-connection line.
        if on_server {
            if let Some(frame) = rewrite(&sid, &ev).await {
                ctx.emitter.emit(frame).await;
                continue;
            }
        }

        // Forward with session_id injected (renderer demuxes on it).
        let mut payload = ev.to_json();
        if let Value::Object(ref mut m) = payload {
            m.insert("session_id".into(), json!(sid));
            if let BridgeEvent::LoginRequired { provider, .. } = &ev {
                // How the card signs it in, and which account.
                if let Some(login) = crate::providers::cli_auth::login_spec(provider) {
                    m.insert("login_kind".into(), json!(login.kind));
                }
                if let Some(acc) = &login_account_id {
                    m.insert("account_id".into(), json!(acc));
                }
            }
            // A staff turn that asked for a follow-up ends, but the
            // exchange goes on with it (`FollowUp`): its last events say
            // so, and the renderer keeps it streaming.
            let ends_turn = matches!(&ev, BridgeEvent::Cost { .. })
                || matches!(&ev, BridgeEvent::Status { status } if status == "done");
            if ends_turn
                && is_staff_turn
                && history_rounds > 0
                && st.intelligence.asks_follow_up(&staff_text(&content))
            {
                m.insert("continues".into(), json!(true));
            }
        }
        ctx.emitter.emit(payload).await;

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
            BridgeEvent::MessageDelta { text } => push_text(&mut content, "text", text),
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
                        && b.get("tool_id").and_then(|x| x.as_str()) == Some(tool_id.as_str())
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
                // One row in the activity ledger, for the Activity / Files /
                // Commands tabs and for what other agents hear of this one
                // (`services::project_peers`). Best-effort: a failed write is
                // swallowed.
                crate::services::activity_logger::record_tool_end(
                    &st.auth.pool,
                    &sid,
                    &session.project_path,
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
            // Bridges that keep a persistent daemon alive across turns
            // (Codex app-server, Antigravity SDK) never naturally close
            // their `rx` channel — the JSON-RPC client holds notification
            // handler closures that each retain a `tx.clone()`, and those
            // handlers stay registered until the daemon shuts down (i.e.
            // until the bridge instance drops, which can't happen until
            // run_send_flow returns, which is itself waiting on `rx`).
            // Without this explicit `break`, the loop hangs forever and
            // the per-session queue can't drain — back-to-back sends
            // accumulate but never get processed. Status:done is always
            // the bridge's final event in the per-turn protocol, so
            // breaking on it is safe across every bridge.
            BridgeEvent::Status { status } if status == "done" => break,
            _ => {}
        }

        // Throttled mid-stream persist so a session-switch + re-open
        // shows the partial-so-far instead of a phantom "Thinking…"
        // with no content. Faithful with what the user sees in
        // fleetify (Python): switching away during a long agent run
        // and back keeps showing the live progress. Skips when
        // content is still empty (no bytes to persist yet).
        partial
            .maybe_persist(&st.auth.pool, &assistant_msg_id, &content, &model_name)
            .await;
    }

    // The turn ended with its stream: what follows is the app's work, not the agent's.
    let measured = turn.finish();

    // The agent's own word on its sign-in feeds the agent scan, so Settings
    // and onboarding agree with what this chat just saw. Only for the System
    // account on this machine: that's the one the scan describes.
    if login_account_id.is_none() && !in_container && !on_server {
        match turn_sign_in {
            Some(false) => crate::providers::cli_auth::note_sign_in_rejected(&session.tool),
            Some(true) => crate::providers::cli_auth::note_signed_in(&session.tool),
            None => {}
        }
    }

    // ── The end of a staff turn ──
    // Run BEFORE the assistant persist so the saved answer is the cleaned
    // one. A follow-up the answer asks for is returned for the next turn.
    let history = if is_staff_turn {
        st.intelligence
            .fleet_turn_ended(&st, &ctx.emitter, &session, &mut content, history_rounds)
            .await
    } else {
        None
    };

    // Finalize the placeholder assistant row we INSERTed before the
    // stream loop. If the bridge produced nothing (immediate abort,
    // empty response), drop the placeholder so the transcript doesn't
    // carry an empty row. Otherwise UPDATE with the final content +
    // cost + usage + model.
    if content.is_empty() {
        delete_placeholder(&st.auth.pool, &assistant_msg_id).await;
    } else {
        persist_final(
            &st.auth.pool,
            &assistant_msg_id,
            content,
            &model_name,
            &usage,
            cost_usd,
            "chat",
        )
        .await;
    }
    // After the message it measured, which its derived row is keyed by (`metrics::derive`).
    metrics::record::save(&st.auth.pool, &measured).await;

    if cost_usd > 0.0 {
        let tokens = TokenCounts::of(&usage);
        let now_utc = chrono::Utc::now();
        let cost_model = model_name.clone().unwrap_or_else(|| "unknown".into());
        insert_cost_event(&st.auth.pool, &sid, &cost_model, tokens, cost_usd, now_utc).await;
        add_to_budget(&st.auth.pool, &sid, cost_usd).await;
        emit_cost_telemetry(
            &sid,
            cost_model,
            tokens,
            cost_usd,
            now_utc,
            decision_id_opt.clone(),
        );
    }

    if let Some(cs) = new_claude_sid {
        if session.claude_session_id.as_deref() != Some(cs.as_str()) {
            // A terminal-linked session keeps the id it has.
            store_reported_upstream(&st.auth.pool, &sid, &cs).await;
        }
    }

    guard::end_turn(&st.auth.pool, st.sm, &sid, "idle").await;

    // What the turn leaves for memory, in the background.
    st.intelligence.session_idle(&st.auth.pool, &session);

    if history.is_some() {
        // The follow-up's replay shows this answer again.
        replayed.push(assistant_msg_id);
    }
    (TurnEnd::Completed, history)
}

/// The text the agent gets for a send, with its hidden side-channel markers
/// taken off, and whether the user's message is stored. An auto-intro and an
/// Enhance are not stored; an Enhance's draft goes to the agent behind the
/// rewrite instructions. `[fleet:resume]` re-sends a prompt whose turn
/// stopped at a sign-in card: its user row is already saved.
pub fn unwrap_hidden_markers(user_text: String) -> (String, bool) {
    let mut text = user_text;
    let mut persist_user = true;
    for marker in [AUTO_INTRO_MARKER, ENHANCE_MARKER, RESUME_MARKER] {
        if marker == ENHANCE_MARKER {
            // An Enhance sends only the user's draft: the agent gets it
            // behind the rewrite instructions.
            if let Some(rest) = text.strip_prefix(marker) {
                let draft = rest.strip_prefix('\n').unwrap_or(rest);
                text = crate::intelligence::installed().rewrite_turn(draft);
                persist_user = false;
            }
            continue;
        }
        if text.starts_with(marker) {
            text = text
                .trim_start_matches(marker)
                .trim_start_matches('\n')
                .to_string();
            persist_user = false;
        }
    }
    (text, persist_user)
}

/// Whether a prompt is a slash command: its first word is `/` and a command
/// name, as the composer reads it (`/review`, `/code-review high`,
/// `/plugin:command`). A prompt that starts with a path (`/src/main.rs has
/// a bug`) is not one: a name holds no `/` or `.`.
pub(super) fn is_slash_command(text: &str) -> bool {
    let head = text.split_whitespace().next().unwrap_or("");
    head.strip_prefix('/').is_some_and(|name| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':'))
    })
}
