use super::*;
use crate::test_support::{home_lock, PinnedFleetifyHome, PinnedHome, RestoreEnv};

/// A session of `tool`, as the database holds one.
async fn session(tool: &str) -> Session {
    let pool = crate::db::init_pool("sqlite::memory:")
        .await
        .expect("open in-memory db");
    sqlx::query(
        "INSERT INTO sessions (id,title,project_path,tool,command,permission_mode,created_at) \
         VALUES ('s1','s1','/p',?,?,'default','2026-01-01T00:00:00Z')",
    )
    .bind(tool)
    .bind(tool)
    .execute(&pool)
    .await
    .expect("insert session row");
    sqlx::query_as("SELECT * FROM sessions WHERE id = 's1'")
        .fetch_one(&pool)
        .await
        .expect("the row")
}

/// The agents that are handed MCP servers on a user's turn, by tool id: the
/// ACP agents too.
fn agents_with_mcp_servers() -> Vec<&'static str> {
    let mut tools = vec![
        "kimi-code",
        "codex-cli",
        "opencode",
        "hermes-agent",
        "grok-build",
        "antigravity-sdk",
    ];
    tools.extend(crate::bridges::acp_agent::PROFILES.iter().map(|p| p.id));
    tools
}

/// The bridge a user's turn of `session` runs on, built as the turn builds
/// it, without the handlers the turn wires.
fn turn_bridge(session: &Session) -> AnyBridge {
    let id = session.id.clone();
    let cwd = session.project_path.clone();
    let mode = session.permission_mode.clone();
    let model = session.model_name.clone();
    let effort = session.effort.clone();
    match session.tool.as_str() {
        "kimi-code" => AnyBridge::Kimi(Arc::new(crate::bridges::kimi::KimiBridge::new(
            id, cwd, mode, model, false, None,
        ))),
        "codex-cli" => AnyBridge::Codex(Arc::new(codex_bridge_for(session, cwd, false))),
        "opencode" => AnyBridge::OpenCode(Arc::new(crate::bridges::opencode::OpenCodeBridge::new(
            id, cwd, mode, model, effort, false, None,
        ))),
        "hermes-agent" => AnyBridge::Hermes(Arc::new(crate::bridges::hermes::HermesBridge::new(
            id, cwd, mode, model, effort, false, None,
        ))),
        "grok-build" => AnyBridge::GrokCli(Arc::new(crate::bridges::grok_cli::GrokCliBridge::new(
            id, cwd, mode, model, effort, false, None,
        ))),
        "antigravity-sdk" => AnyBridge::AntigravitySdk(Arc::new(
            crate::bridges::antigravity_sdk::AntigravitySdkBridge::new(
                id, cwd, mode, model, false, None, None,
            ),
        )),
        tool => AnyBridge::AcpAgent(Arc::new(crate::bridges::acp_agent::AcpAgentBridge::new(
            crate::bridges::acp_agent::profile(tool).expect("an ACP agent"),
            id,
            cwd,
            mode,
            model,
            false,
            None,
        ))),
    }
}

/// The names of the MCP servers `bridge` hands its agent when it starts, and
/// when a cold start runs on its copy of the bridge.
fn servers_at_start(bridge: &AnyBridge) -> (Vec<String>, Vec<String>) {
    let names = |map: std::collections::BTreeMap<String, Value>| map.into_keys().collect();
    match bridge {
        AnyBridge::Kimi(b) => (names(b.mcp_map()), names(b.cold_start_copy().mcp_map())),
        AnyBridge::Codex(b) => (names(b.mcp_map()), names(b.cold_start_copy().mcp_map())),
        AnyBridge::OpenCode(b) => (names(b.mcp_map()), names(b.cold_start_copy().mcp_map())),
        AnyBridge::Hermes(b) => (names(b.mcp_map()), names(b.cold_start_copy().mcp_map())),
        AnyBridge::GrokCli(b) => (names(b.mcp_map()), names(b.cold_start_copy().mcp_map())),
        AnyBridge::AcpAgent(b) => (names(b.mcp_map()), names(b.cold_start_copy().mcp_map())),
        // One SDK process a turn: there is no cold start on a copy.
        AnyBridge::AntigravitySdk(b) => (names(b.mcp_map()), names(b.mcp_map())),
        _ => panic!("not an agent that is handed MCP servers"),
    }
}

/// A side question's turn hands its agent no MCP servers at all, Fleet's
/// built-ins included: not when the agent starts, and not when a cold start
/// runs on a copy of the bridge. The same agent on a user's turn gets the
/// session's servers.
#[tokio::test]
async fn a_side_question_hands_its_agent_no_mcp_servers() {
    let mut sessions = Vec::new();
    for tool in agents_with_mcp_servers() {
        sessions.push(session(tool).await);
    }
    let _env = home_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _home = PinnedFleetifyHome::new();
    crate::services::mcp_registry::add(
        "user_tools",
        json!({ "type": "stdio", "command": "user-tools", "args": [] }),
    )
    .expect("register a server");

    for session in &sessions {
        let tool = session.tool.as_str();
        let (turn, turn_cold) = servers_at_start(&turn_bridge(session));
        assert!(turn.iter().any(|s| s == "user_tools"), "{tool}: {turn:?}");
        assert_eq!(turn_cold, turn, "{tool}");

        let side =
            side_question_bridge(session, "/p", "side-1").unwrap_or_else(|e| panic!("{tool}: {e}"));
        assert_eq!(servers_at_start(&side), (vec![], vec![]), "{tool}");
    }
}

/// A side question on Ollama asks the daemon a user's turn asks
/// ([`ollama_base_url`]): the one saved in fleet.config.json in Fleetify's
/// home, `~/.fleetify` when FLEETIFY_HOME is unset, else this machine's.
/// Never the one `$OLLAMA_HOST` names: the question carries the transcript.
#[tokio::test]
async fn a_side_question_on_ollama_asks_the_daemon_a_turn_asks() {
    let session = session("ollama").await;
    let home = tempfile::tempdir().expect("a temp dir");
    let _home = PinnedHome::new(home.path());
    let _env = RestoreEnv::saving(&["FLEETIFY_HOME", "OLLAMA_HOST"]);
    std::env::remove_var("FLEETIFY_HOME");
    std::env::set_var("OLLAMA_HOST", "10.9.9.9:11434");
    let config = home.path().join(".fleetify").join("fleet.config.json");
    std::fs::create_dir_all(config.parent().expect("a folder")).expect("Fleetify's home");
    let asked = || match side_question_bridge(&session, "/p", "side-1") {
        Ok(AnyBridge::OpenAICompat(b)) => b.base_url.clone(),
        _ => panic!("an Ollama side question runs on the OpenAI-compatible bridge"),
    };

    assert_eq!(ollama_base_url(), "http://127.0.0.1:11434");
    assert_eq!(asked(), "http://127.0.0.1:11434");

    for (saved, url) in [
        ("192.168.1.50:11434", "http://192.168.1.50:11434"),
        ("http://ollama-box:11500/", "http://ollama-box:11500"),
        ("   ", "http://127.0.0.1:11434"),
    ] {
        let cfg = json!({ "providers": { "ollama_base_url": saved } });
        std::fs::write(&config, cfg.to_string()).expect("save the config");
        assert_eq!(ollama_base_url(), url, "{saved:?}");
        assert_eq!(asked(), url, "{saved:?}");
    }
}
