use super::*;

async fn session(st: &AppState, id: &str, title: &str, template: Option<&str>) -> Session {
    sqlx::query(
        "INSERT INTO sessions (id,title,project_path,tool,command,permission_mode,\
         created_at,agent_template) VALUES (?,?,'/p','claude-code','claude-code','default',?,?)",
    )
    .bind(id)
    .bind(title)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(template)
    .execute(&st.auth.pool)
    .await
    .unwrap();
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(&st.auth.pool)
        .await
        .unwrap()
}

/// The basic build has no orchestrator prompt and no built-in template: the
/// Fleet session and an agent naming a template start with no prompt.
#[tokio::test]
async fn the_basic_build_starts_every_session_without_a_prompt() {
    let st = crate::test_support::app_state().await;
    let fleet = session(&st, "f1", "Staff Agent", Some(TEMPLATE)).await;
    let agent = session(&st, "a1", "Agent", Some(TEMPLATE)).await;
    let plain = session(&st, "a2", "Agent", None).await;
    assert_eq!(fleet_prompt(&st, &fleet).await, None);
    assert_eq!(system_prompt_for(&st, &fleet).await, None);
    assert_eq!(system_prompt_for(&st, &agent).await, None);
    assert_eq!(system_prompt_for(&st, &plain).await, None);
}

const TEMPLATE: &str = "reverse_engineering";
