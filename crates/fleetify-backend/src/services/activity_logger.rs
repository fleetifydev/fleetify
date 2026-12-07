//! Activity ledger writer. Faithful port of
//! `services/activity_logger.py`.
//!
//! Bridges call `record_tool_event()` whenever a tool finishes. We
//! classify the tool name to a stable `kind` (file_edit / command /
//! web_fetch / etc.), build a one-line summary, write a session_activity
//! row, and fire telemetry::emit_activity off into the outbox.
//!
//! Best-effort: a failing INSERT logs and returns Ok(()) so the
//! streaming event loop is never broken by ledger writes.

use anyhow::Result;
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::telemetry;

/// Map a tool name to a stable activity kind. Unknown tools fall through
/// to the generic 'tool' bucket.
pub fn classify_tool(name: &str) -> &'static str {
    match name {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Delete" | "Move" => "file_edit",
        "Read" => "file_read",
        "Bash" => "command",
        "WebFetch" | "WebSearch" => "web_fetch",
        "ExitPlanMode" | "EnterPlanMode" => "plan",
        _ => "tool",
    }
}

/// Build the one-line summary the UI shows next to the kind icon —
/// picks the most informative field for each tool family.
pub fn summarise_tool_input(name: &str, tool_input: &Value) -> String {
    let pick_str = |key: &str| -> Option<String> {
        tool_input
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let cap = |s: String, n: usize| -> String {
        if s.chars().count() <= n {
            s
        } else {
            s.chars().take(n).collect()
        }
    };

    match name {
        "Bash" => cap(
            pick_str("command").unwrap_or_else(|| "(empty command)".into()),
            200,
        ),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Delete" | "Move" | "Read" => cap(
            file_path_of(tool_input).unwrap_or_else(|| format!("({name})")),
            200,
        ),
        "WebFetch" => cap(pick_str("url").unwrap_or_else(|| "(WebFetch)".into()), 200),
        "WebSearch" => cap(
            pick_str("query").unwrap_or_else(|| "(WebSearch)".into()),
            200,
        ),
        "Grep" | "Glob" => cap(
            pick_str("pattern").unwrap_or_else(|| format!("({name})")),
            200,
        ),
        "Agent" | "Task" => cap(
            pick_str("prompt").unwrap_or_else(|| format!("({name})")),
            160,
        ),
        _ => {
            // Generic fallback — first informative string field.
            for k in ["description", "path", "query", "command"] {
                if let Some(s) = pick_str(k) {
                    return cap(s, 200);
                }
            }
            name.to_string()
        }
    }
}

/// The file a file tool works on. Agents name it differently: Claude's
/// tools and the ACP bridges `file_path`, others `path`, `filePath` or
/// `notebook_path`, Codex's file changes each change's `path` (the first
/// one), and an ACP call its first location.
fn file_path_of(tool_input: &Value) -> Option<String> {
    let text = |v: Option<&Value>| {
        v.and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    for key in ["file_path", "path", "filePath", "notebook_path"] {
        if let Some(p) = text(tool_input.get(key)) {
            return Some(p);
        }
    }
    ["changes", "locations"].into_iter().find_map(|key| {
        tool_input
            .get(key)
            .and_then(|v| v.as_array())
            .and_then(|items| items.iter().find_map(|item| text(item.get("path"))))
    })
}

/// Direct write into the activity ledger. Best-effort: write failures
/// log + return Ok so streaming isn't broken.
pub async fn record_activity(
    pool: &SqlitePool,
    session_id: &str,
    project_path: Option<&str>,
    kind: &str,
    summary: &str,
    payload: Option<&Value>,
) -> Result<()> {
    let row_id = uuid::Uuid::new_v4().to_string();
    let row_ts = Utc::now();
    // Cap summary + payload defensively (matches Python's 500/4000 caps).
    let summary_capped: String = summary.chars().take(500).collect();
    let payload_str: Option<String> = payload.and_then(|p| {
        serde_json::to_string(p)
            .ok()
            .map(|s| s.chars().take(4000).collect::<String>())
    });

    let write_res = sqlx::query(
        "INSERT INTO session_activity \
         (id, session_id, project_path, kind, summary, payload_json, ts) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&row_id)
    .bind(session_id)
    .bind(project_path)
    .bind(kind)
    .bind(&summary_capped)
    .bind(payload_str.as_deref())
    .bind(row_ts.to_rfc3339())
    .execute(pool)
    .await;
    if let Err(e) = write_res {
        tracing::warn!(
            target: "activity",
            "activity.write_failed session_id={session_id} kind={kind} err={e}"
        );
    }

    // Fire-and-forget telemetry. Truncation handled inside emit_activity.
    let session_id_owned = session_id.to_string();
    let kind_owned = kind.to_string();
    let summary_for_telemetry = summary.to_string();
    tokio::spawn(async move {
        let _ = telemetry::emit_activity(
            &session_id_owned,
            &kind_owned,
            Some(&summary_for_telemetry),
            row_ts,
        )
        .await;
    });

    Ok(())
}

/// Insert several activity rows in ONE transaction — one fsync under
/// WAL+NORMAL instead of N+1 — and emit their telemetry from a single
/// background task instead of one `tokio::spawn` per row. Used by the
/// TodoWrite explode path, which previously issued an autocommitted
/// INSERT plus a spawn for every todo (a 15-item TodoWrite meant 16
/// commits and 16 spawns). Best-effort: a failed write logs and is
/// swallowed so the bridge stream is never broken.
///
/// Each row keeps a distinct, increasing `ts` (matching the old
/// successive `Utc::now()` calls), so the umbrella row still sorts after
/// its todos in the renderer's ts-ordered Tasks panel.
async fn record_activity_batch(
    pool: &SqlitePool,
    session_id: &str,
    project_path: Option<&str>,
    rows: Vec<(&'static str, String, Option<Value>)>,
) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }

    struct Prepared {
        id: String,
        kind: &'static str,
        summary: String,
        payload_str: Option<String>,
        ts: chrono::DateTime<Utc>,
        ts_str: String,
    }
    let prepared: Vec<Prepared> = rows
        .into_iter()
        .map(|(kind, summary, payload)| {
            let ts = Utc::now();
            let summary_capped: String = summary.chars().take(500).collect();
            let payload_str: Option<String> = payload.and_then(|p| {
                serde_json::to_string(&p)
                    .ok()
                    .map(|s| s.chars().take(4000).collect::<String>())
            });
            Prepared {
                id: uuid::Uuid::new_v4().to_string(),
                kind,
                summary: summary_capped,
                payload_str,
                ts,
                ts_str: ts.to_rfc3339(),
            }
        })
        .collect();

    let write_res: std::result::Result<(), sqlx::Error> = async {
        let mut tx = pool.begin().await?;
        for p in &prepared {
            sqlx::query(
                "INSERT INTO session_activity \
                 (id, session_id, project_path, kind, summary, payload_json, ts) \
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&p.id)
            .bind(session_id)
            .bind(project_path)
            .bind(p.kind)
            .bind(&p.summary)
            .bind(p.payload_str.as_deref())
            .bind(&p.ts_str)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }
    .await;
    if let Err(e) = write_res {
        tracing::warn!(
            target: "activity",
            "activity.batch_write_failed session_id={session_id} rows={} err={e}",
            prepared.len()
        );
    }

    // One background task emits all rows' telemetry (was one spawn per row).
    let session_id_owned = session_id.to_string();
    let emits: Vec<(&'static str, String, chrono::DateTime<Utc>)> = prepared
        .into_iter()
        .map(|p| (p.kind, p.summary, p.ts))
        .collect();
    tokio::spawn(async move {
        for (kind, summary, ts) in emits {
            let _ = telemetry::emit_activity(&session_id_owned, kind, Some(&summary), ts).await;
        }
    });

    Ok(())
}

/// Records the tool whose call `tool_id` just ended, finding its name and
/// input among the turn's `content` blocks so far (its `tool_use` block).
/// Both turn loops call it, the user's turns' and a dispatched task's, so a
/// task Fleet gave out shows in the ledger like one the user typed.
pub async fn record_tool_end(
    pool: &SqlitePool,
    session_id: &str,
    project_path: &str,
    content: &[Value],
    tool_id: &str,
    output: &str,
    is_error: bool,
) {
    let Some((tool_name, tool_input)) = content.iter().rev().find_map(|b| {
        (b.get("type").and_then(|x| x.as_str()) == Some("tool_use")
            && b.get("tool_id").and_then(|x| x.as_str()) == Some(tool_id))
        .then(|| {
            (
                b.get("tool_name").and_then(|x| x.as_str()).unwrap_or(""),
                b.get("input"),
            )
        })
    }) else {
        return;
    };
    if tool_name.is_empty() {
        return;
    }
    let _ = record_tool_event(
        pool,
        session_id,
        Some(project_path),
        tool_name,
        tool_input,
        Some(output),
        is_error,
        None,
    )
    .await;
}

/// Persist one tool-end event from the bridge's stream loop. Special-
/// cases `TodoWrite` to explode each todo into its own row + an
/// umbrella `tool` row, matching the renderer's Tasks panel contract.
// 8 args is one over the default 7; refactor to a struct is out of scope for this cleanup.
#[allow(clippy::too_many_arguments)]
pub async fn record_tool_event(
    pool: &SqlitePool,
    session_id: &str,
    project_path: Option<&str>,
    tool_name: &str,
    tool_input: Option<&Value>,
    output: Option<&str>,
    is_error: bool,
    duration_ms: Option<u64>,
) -> Result<()> {
    let empty = Value::Object(Default::default());
    let inp = tool_input.unwrap_or(&empty);

    // Special-case TodoWrite: explode items + record umbrella row.
    if tool_name == "TodoWrite" {
        if let Some(todos) = inp.get("todos").and_then(|v| v.as_array()) {
            let mut rows: Vec<(&'static str, String, Option<Value>)> =
                Vec::with_capacity(todos.len() + 1);
            for todo in todos {
                let Some(obj) = todo.as_object() else {
                    continue;
                };
                let content = obj
                    .get("content")
                    .and_then(|v| v.as_str())
                    .or_else(|| obj.get("text").and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if content.is_empty() {
                    continue;
                }
                let status = obj
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("pending")
                    .to_string();
                let summary: String = format!("[{status}] {content}").chars().take(500).collect();
                let mut payload = json!({ "status": status });
                if let Some(af) = obj.get("activeForm") {
                    payload["activeForm"] = af.clone();
                }
                rows.push(("todo", summary, Some(payload)));
            }
            let count = todos.len();
            rows.push((
                "tool",
                format!("TodoWrite · {count} items"),
                Some(json!({ "tool": "TodoWrite" })),
            ));
            return record_activity_batch(pool, session_id, project_path, rows).await;
        }
    }

    let kind: &str = if is_error {
        "error"
    } else {
        classify_tool(tool_name)
    };
    let summary = summarise_tool_input(tool_name, inp);

    let mut payload = json!({ "tool": tool_name });
    if let Some(d) = duration_ms {
        if d > 0 {
            payload["duration_ms"] = json!(d);
        }
    }
    if is_error {
        payload["error"] = Value::Bool(true);
    }
    if let Some(o) = output {
        let excerpt: String = o.chars().take(600).collect();
        if !excerpt.is_empty() {
            payload["output"] = Value::String(excerpt);
        }
    }

    record_activity(
        pool,
        session_id,
        project_path,
        kind,
        &summary,
        Some(&payload),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classify_tool_maps_to_stable_kinds() {
        assert_eq!(classify_tool("Edit"), "file_edit");
        assert_eq!(classify_tool("Write"), "file_edit");
        assert_eq!(classify_tool("NotebookEdit"), "file_edit");
        assert_eq!(classify_tool("Read"), "file_read");
        assert_eq!(classify_tool("Bash"), "command");
        assert_eq!(classify_tool("WebFetch"), "web_fetch");
        assert_eq!(classify_tool("WebSearch"), "web_fetch");
        assert_eq!(classify_tool("EnterPlanMode"), "plan");
        // Unknown → generic 'tool' bucket.
        assert_eq!(classify_tool("SomethingWeird"), "tool");
    }

    #[test]
    fn summarise_tool_input_picks_informative_field() {
        assert_eq!(
            summarise_tool_input("Bash", &json!({ "command": "ls -la" })),
            "ls -la"
        );
        assert_eq!(
            summarise_tool_input("Edit", &json!({ "file_path": "src/x.rs" })),
            "src/x.rs"
        );
        assert_eq!(summarise_tool_input("Read", &json!({})), "(Read)");
        assert_eq!(
            summarise_tool_input("WebSearch", &json!({ "query": "rust async" })),
            "rust async"
        );
        // Generic fallback hits the description field.
        assert_eq!(
            summarise_tool_input(
                "WeirdTool",
                &json!({ "description": "do a thing", "other": 1 })
            ),
            "do a thing"
        );
        // Bash with empty command surfaces the placeholder.
        assert_eq!(
            summarise_tool_input("Bash", &json!({ "command": "" })),
            "(empty command)"
        );
    }

    #[test]
    fn summarise_caps_long_strings_at_200() {
        let long = "x".repeat(500);
        let s = summarise_tool_input("Bash", &json!({ "command": long }));
        assert_eq!(s.chars().count(), 200);
    }
}
