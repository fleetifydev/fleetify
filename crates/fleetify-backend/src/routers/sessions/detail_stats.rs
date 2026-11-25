//! The session detail view, its routing, and usage statistics.

use super::*;

// ── detail + stats (pure DB, faithful) ──────────────────────────────
pub(super) async fn session_detail(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let msgs = sqlx::query_as::<_, Message>(
        "SELECT * FROM messages WHERE session_id = ? ORDER BY timestamp",
    )
    .bind(&id)
    .fetch_all(&st.auth.pool)
    .await?;
    let mut total_cost = 0.0;
    let (mut it, mut ot, mut cr, mut cw) = (0i64, 0i64, 0i64, 0i64);
    let mut last_model = s.model_name.clone();
    let mut assistant_turns = 0;
    for m in &msgs {
        total_cost += m.cost_usd;
        if m.role == "assistant" {
            assistant_turns += 1;
        }
        if let Some(u) = &m.usage_json {
            if let Ok(v) = serde_json::from_str::<Value>(u) {
                it += v.get("input_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                ot += v.get("output_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                cr += v
                    .get("cache_read_tokens")
                    .or_else(|| v.get("cache_read_input_tokens"))
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0);
                cw += v
                    .get("cache_write_tokens")
                    .or_else(|| v.get("cache_creation_input_tokens"))
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0);
            }
        }
        if m.model.is_some() {
            last_model = m.model.clone();
        }
    }
    // Aggregate the per-session activity ledger into the detail surface the
    // Fleet panel renders: tool-call counts (bucketed), the latest todo list,
    // and the persisted memory items. These used to be hard-coded empty, so
    // the panel always looked bare regardless of what the agent had done.
    let acts = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT kind, payload_json FROM session_activity WHERE session_id = ? ORDER BY ts",
    )
    .bind(&id)
    .fetch_all(&st.auth.pool)
    .await
    .unwrap_or_default();
    let mut tools: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    let mut todos: Value = json!([]);
    for (kind, payload) in &acts {
        let parsed = payload
            .as_ref()
            .and_then(|p| serde_json::from_str::<Value>(p).ok());
        let name = match kind.as_str() {
            "file_edit" => "Edit".to_string(),
            "file_read" => "Read".to_string(),
            "command" => "Bash".to_string(),
            "web_fetch" => "WebFetch".to_string(),
            "todo" => {
                if let Some(v) = &parsed {
                    todos = if v.is_array() {
                        v.clone()
                    } else {
                        v.get("todos").cloned().unwrap_or_else(|| json!([]))
                    };
                }
                continue;
            }
            "plan" | "note" | "error" => continue,
            _ => parsed
                .as_ref()
                .and_then(|v| v.get("tool").and_then(|t| t.as_str()).map(String::from))
                .unwrap_or_else(|| kind.clone()),
        };
        *tools.entry(name).or_insert(0) += 1;
    }
    let mem_rows = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT title, content, kind, created_at FROM session_memory \
         WHERE session_id = ? ORDER BY created_at DESC",
    )
    .bind(&id)
    .fetch_all(&st.auth.pool)
    .await
    .unwrap_or_default();
    let memory_items: Vec<Value> = mem_rows
        .into_iter()
        .map(|(title, content, kind, created_at)| {
            json!({ "title": title, "content": content, "kind": kind, "created_at": created_at })
        })
        .collect();

    Ok(Json(json!({
        "session_id": id,
        "message_count": msgs.len(),
        "assistant_turns": assistant_turns,
        "total_cost_usd": total_cost,
        "model": last_model,
        "created_at": s.created_at,
        "permission_mode": s.permission_mode,
        "project_path": s.project_path,
        "tokens": {"input": it, "output": ot, "cache_read": cr, "cache_write": cw,
                   "last_input": 0, "last_cache_read": 0},
        "tools": tools,
        "todos": todos,
        "memory_items": memory_items,
        "plans": []
    })))
}

/// `GET /api/sessions/:id/routing` — returns the session's current routing
/// pin joined against its originating `routing_decisions` row, so the chat
/// header can render a "Auto-routed → claude-sonnet-4-6" chip with the
/// rationale visible on hover.
///
/// Response shape:
///   { ok: true, routing: { agent, model, source, rationale } | null }
///
/// `routing` is `null` when the session hasn't been pinned/routed yet
/// (fresh session before the first turn lands). Ownership is enforced
/// the same way `get_session` does it — a foreign user reading another
/// user's session id gets a 403.
pub(super) async fn get_session_routing(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = owned(&st, &id, &user.id).await?;
    let info = crate::services::routing::persist::load_session_routing(&st.auth.pool, &id).await;
    let routing = info.map(|r| {
        json!({
            "agent": r.agent,
            "model": r.model,
            "source": r.source,
            "rationale": r.rationale,
        })
    });
    Ok(Json(json!({ "ok": true, "routing": routing })))
}

#[derive(Deserialize)]
pub(super) struct BulkStatsQ {
    /// Comma-separated session ids; absent or empty means every session.
    ids: Option<String>,
}

/// Sums one token count out of `messages.usage_json`. Each finished turn
/// stores the usage its bridge reported (`BridgeEvent::Cost`) there, keyed
/// `input_tokens` / `output_tokens` / `cache_read_tokens` /
/// `cache_write_tokens`; `alt` is the Anthropic API spelling, the fallback
/// `session_detail` reads too. Rows whose usage isn't valid JSON count as
/// zero rather than failing the whole query.
fn usage_sum_sql(key: &str, alt: Option<&str>) -> String {
    let value = match alt {
        Some(alt) => format!(
            "COALESCE(json_extract(m.usage_json,'$.{key}'),json_extract(m.usage_json,'$.{alt}'))"
        ),
        None => format!("json_extract(m.usage_json,'$.{key}')"),
    };
    format!(
        "CAST(COALESCE(SUM(CASE WHEN json_valid(m.usage_json) \
         THEN CAST({value} AS INTEGER) END),0) AS INTEGER)"
    )
}

/// `GET /api/sessions/stats/bulk[?ids=a,b]` — per-session message count,
/// cost, token totals and last model, keyed by session id. Same source and
/// key handling as `GET /api/sessions/{id}/detail`, aggregated in SQL so the
/// sidebar and Fleet panel can poll it for every session at once.
pub(super) async fn stats_bulk(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<BulkStatsQ>,
) -> Result<Json<Value>, ApiError> {
    let ids: Vec<&str> = q
        .ids
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let ids_json = (!ids.is_empty()).then(|| json!(ids).to_string());
    let sql = format!(
        "SELECT s.id, COUNT(m.id), COALESCE(SUM(m.cost_usd),0.0), {input}, {output}, \
         {cache_read}, {cache_write}, \
         COALESCE((SELECT lm.model FROM messages lm \
                   WHERE lm.session_id = s.id AND lm.model IS NOT NULL AND lm.model <> '' \
                   ORDER BY lm.timestamp DESC LIMIT 1), s.model_name) \
         FROM messages m JOIN sessions s ON s.id = m.session_id \
         WHERE s.user_id = ?1 AND (?2 IS NULL OR s.id IN (SELECT value FROM json_each(?2))) \
         GROUP BY s.id",
        input = usage_sum_sql("input_tokens", None),
        output = usage_sum_sql("output_tokens", None),
        cache_read = usage_sum_sql("cache_read_tokens", Some("cache_read_input_tokens")),
        cache_write = usage_sum_sql("cache_write_tokens", Some("cache_creation_input_tokens")),
    );
    type Row = (String, i64, f64, i64, i64, i64, i64, Option<String>);
    // Safe: only `usage_sum_sql`'s expressions are formatted in, of column names given here.
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(&user.id)
        .bind(&ids_json)
        .fetch_all(&st.auth.pool)
        .await?;
    let mut out = serde_json::Map::new();
    for (sid, count, cost, input, output, cache_read, cache_write, last_model) in rows {
        out.insert(
            sid,
            json!({"message_count": count, "total_cost_usd": cost, "last_model": last_model,
                   "input_tokens": input, "output_tokens": output,
                   "cache_tokens": cache_read + cache_write}),
        );
    }
    Ok(Json(Value::Object(out)))
}

pub(super) async fn stats_overview(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>, ApiError> {
    let (sessions,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM sessions WHERE user_id = ?")
        .bind(&user.id)
        .fetch_one(&st.auth.pool)
        .await?;
    let (messages,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM messages WHERE session_id IN \
         (SELECT id FROM sessions WHERE user_id = ?)",
    )
    .bind(&user.id)
    .fetch_one(&st.auth.pool)
    .await?;
    // Phase 3: token/heatmap/streak aggregation. Faithful shape, zeros now.
    Ok(Json(json!({
        "sessions": sessions, "messages": messages, "total_tokens": 0,
        "input_tokens": 0, "output_tokens": 0, "cache_tokens": 0,
        "active_days": 0, "current_streak": 0, "longest_streak": 0,
        "peak_hour": null, "favorite_model": null, "heatmap": {}
    })))
}
