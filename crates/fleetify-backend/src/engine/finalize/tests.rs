use super::*;

async fn pool_with_session(id: &str) -> sqlx::SqlitePool {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    sqlx::query(
        "INSERT INTO sessions (id,title,project_path,tool,command,permission_mode,created_at) \
         VALUES (?,'s','/p','claude-code','claude-code','default',?)",
    )
    .bind(id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&pool)
    .await
    .unwrap();
    pool
}

async fn row(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Option<(String, String, Option<String>, Option<String>, f64)> {
    sqlx::query_as("SELECT role, content, model, usage_json, cost_usd FROM messages WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_turn_streams_into_a_placeholder_and_ends_with_its_answer() {
    let pool = pool_with_session("s1").await;
    let id = insert_placeholder(&pool, "s1").await;
    let (role, content, ..) = row(&pool, &id).await.unwrap();
    assert_eq!((role.as_str(), content.as_str()), ("assistant", "[]"));

    let answer = vec![json!({"type": "text", "text": "hi"})];
    let model = Some("m".to_string());
    // The first partial write is held back by the throttle.
    let mut partial = PartialPersist::start();
    partial.maybe_persist(&pool, &id, &answer, &model).await;
    assert_eq!(row(&pool, &id).await.unwrap().1, "[]");

    let usage = json!({"input_tokens": 3});
    persist_final(&pool, &id, answer.clone(), &model, &usage, 0.5, "chat").await;
    let (_, content, m, u, cost) = row(&pool, &id).await.unwrap();
    assert_eq!(content, Value::Array(answer).to_string());
    assert_eq!(m.as_deref(), Some("m"));
    assert_eq!(u, Some(usage.to_string()));
    assert_eq!(cost, 0.5);

    // A null usage is stored as no usage.
    persist_final(&pool, &id, vec![], &None, &Value::Null, 0.0, "dispatch").await;
    assert_eq!(row(&pool, &id).await.unwrap().3, None);
}

#[tokio::test]
async fn a_turn_that_produced_nothing_leaves_no_row() {
    let pool = pool_with_session("s1").await;
    let id = insert_placeholder(&pool, "s1").await;
    delete_placeholder(&pool, &id).await;
    assert!(row(&pool, &id).await.is_none());
}

#[tokio::test]
async fn a_turns_cost_goes_to_its_events_and_its_budget() {
    let pool = pool_with_session("s1").await;
    let tokens = TokenCounts::of(&json!({
        "input_tokens": 1, "output_tokens": 2, "cache_read_tokens": 3, "cache_write_tokens": 4
    }));
    let at = chrono::Utc::now();
    insert_cost_event(&pool, "s1", "m", tokens, 0.25, at).await;
    add_to_budget(&pool, "s1", 0.25).await;
    add_to_budget(&pool, "s1", 0.5).await;
    let ev: (String, String, i64, i64, i64, i64, f64, String) = sqlx::query_as(
        "SELECT session_id, model, input_tokens, output_tokens, cache_read, cache_write, \
         cost_usd, timestamp FROM cost_events",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        ev,
        ("s1".into(), "m".into(), 1, 2, 3, 4, 0.25, at.to_rfc3339())
    );
    let used: f64 = sqlx::query_scalar("SELECT budget_used FROM sessions WHERE id = 's1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(used, 0.75);
}

#[test]
fn missing_token_counts_read_as_zero() {
    let t = TokenCounts::of(&json!({"output_tokens": 7}));
    assert_eq!(
        (t.input, t.output, t.cache_read, t.cache_write),
        (0, 7, 0, 0)
    );
    let t = TokenCounts::of(&Value::Null);
    assert_eq!(
        (t.input, t.output, t.cache_read, t.cache_write),
        (0, 0, 0, 0)
    );
}
