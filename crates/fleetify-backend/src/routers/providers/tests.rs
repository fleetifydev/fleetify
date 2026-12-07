use super::*;
use crate::services::model_catalog::{parse_remote_catalog, remote_catalog_cache};

#[test]
fn ollama_installed_combines_running_daemon_and_cli_presence() {
    // The daemon answering proves Ollama is installed; so does the CLI
    // being on disk. Only when NEITHER holds is Ollama genuinely absent.
    // This is the fix for "installed but the picker shows Installable":
    // the first scan's 2 s HTTP probe can lose the race to a slow daemon,
    // so install state must not hinge on `running` alone.
    assert!(!ollama_installed(false, false));
    assert!(ollama_installed(true, false)); // daemon up, CLI off PATH
    assert!(ollama_installed(false, true)); // CLI present, daemon stopped
    assert!(ollama_installed(true, true));
}

#[test]
fn ollama_bin_candidates_lists_os_known_install_paths() {
    // The official installers drop `ollama` at fixed locations a
    // GUI-launched app's PATH may miss, so we probe them by absolute path.
    let cands = ollama_bin_candidates();
    let as_str: Vec<String> = cands
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    #[cfg(target_os = "linux")]
    {
        assert!(as_str.iter().any(|p| p == "/usr/local/bin/ollama"));
        assert!(as_str.iter().any(|p| p == "/usr/bin/ollama"));
    }
    #[cfg(target_os = "macos")]
    {
        assert!(as_str.iter().any(|p| p == "/usr/local/bin/ollama"));
        assert!(as_str
            .iter()
            .any(|p| p.ends_with("Ollama.app/Contents/Resources/ollama")));
    }
    #[cfg(target_os = "windows")]
    {
        // LOCALAPPDATA / ProgramFiles are effectively always set on Windows.
        assert!(as_str.iter().any(|p| p.ends_with("ollama.exe")));
    }
}

#[tokio::test]
async fn http_health_cache_round_trip() {
    let cache = HttpHealthCache::default();
    assert!(cache.get().await.is_none(), "cold cache returns None");
    let mut snapshot = HashMap::new();
    snapshot.insert(
        "openai".to_string(),
        HealthSnapshot::Ok {
            latency_ms: 142,
            model_count: Some(36),
        },
    );
    snapshot.insert(
        "perplexity".to_string(),
        HealthSnapshot::Failed {
            code: "AUTH".into(),
            message: Some("401".into()),
        },
    );
    cache.set(snapshot.clone()).await;
    let read = cache.get().await.expect("cache populated");
    assert_eq!(read.len(), 2);
    assert!(matches!(
        read.get("openai"),
        Some(HealthSnapshot::Ok {
            latency_ms: 142,
            ..
        })
    ));
    cache.invalidate().await;
    assert!(cache.get().await.is_none(), "invalidate clears cache");
}

#[tokio::test]
async fn http_health_cache_concurrent_writes_dont_panic() {
    let cache = HttpHealthCache::default();
    let mut handles = Vec::new();
    for i in 0..20 {
        let c = cache.clone();
        handles.push(tokio::spawn(async move {
            let mut s = HashMap::new();
            s.insert(
                format!("id-{i}"),
                HealthSnapshot::Ok {
                    latency_ms: i * 10,
                    model_count: None,
                },
            );
            c.set(s).await;
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    assert!(
        cache.get().await.is_some(),
        "some writer's snapshot survived"
    );
}

/// Minimal AppState — mirrors the build_app helper in routers/internal.rs.
/// Everything but the caches is empty/default.
async fn test_app_state() -> crate::routers::AppState {
    use crate::auth::{AuthConfig, AuthState};
    use crate::routers::AppState;
    use crate::services::remote::{RemoteManager, RemoteManagerConfig};
    use std::sync::Arc;

    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let cfg = Arc::new(crate::config::AppConfig::load(None).expect("config/default.toml"));
    let auth_cfg = Arc::new(AuthConfig::from_env());
    let jwks = crate::auth::default_jwks_cache(&auth_cfg.jwks_url);
    let sm: &'static crate::session_manager::SessionManager =
        Box::leak(Box::new(crate::session_manager::SessionManager::for_tests()));
    let routing = crate::services::routing::RoutingOrchestrator::with_empty_defaults(false);
    let remote = RemoteManager::new(pool.clone(), RemoteManagerConfig::for_tests());
    AppState {
        auth: AuthState {
            pool,
            cfg: auth_cfg,
            jwks,
        },
        app_cfg: cfg,
        sm,
        internal_secret: Arc::new("test-secret".to_string()),
        shell_secret: Arc::new("test-shell-secret".to_string()),
        routing,
        permission_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        ask_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        agent_scan_cache: AgentScanCache::default(),
        http_health_cache: HttpHealthCache::default(),
        remote,
        session_rt: crate::test_support::session_rt().await,
        intelligence: crate::intelligence::installed(),
        session_backends: Default::default(),
    }
}

async fn get_json(app: &axum::Router, uri: &str) -> Value {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;
    let resp = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "{uri}");
    serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap()
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn providers_scan_refresh_rescans_instead_of_serving_the_cache() {
    // The scan runs the Python probe, which starts in the helper folder.
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _home = crate::test_support::PinnedFleetifyHome::new();
    // The check after a sign-in must not read the scan from before it.
    let state = test_app_state().await;
    let mut stale = HashMap::new();
    stale.insert(
        "kimi-code".to_string(),
        json!({"installed": true, "authenticated": true, "path": "/stale/kimi"}),
    );
    state.agent_scan_cache.set(stale).await;
    let app = router().with_state(state);

    let cached = get_json(&app, "/providers/scan").await;
    assert_eq!(cached["kimi_code"]["path"], "/stale/kimi");
    let fresh = get_json(&app, "/providers/scan?refresh=1").await;
    assert_ne!(fresh["kimi_code"]["path"], "/stale/kimi");
}

#[tokio::test]
async fn scan_reads_show_an_agent_that_refused_to_start_as_signed_out() {
    let cache = AgentScanCache::default();
    let mut snap = HashMap::new();
    for id in ["grok-build", "codex-cli"] {
        snap.insert(
            id.to_string(),
            json!({"id": id, "installed": true, "authenticated": true}),
        );
    }
    cache.set(snap).await;

    crate::providers::cli_auth::note_sign_in_rejected("grok-build");
    let got = cache.get().await.unwrap();
    assert_eq!(got["grok-build"]["authenticated"], false);
    assert_eq!(got["codex-cli"]["authenticated"], true);
    let fresh = cache.get_fresh(AGENT_SCAN_MAX_AGE).await.unwrap();
    assert_eq!(fresh["grok-build"]["authenticated"], false);

    // A session that works lifts it at once, without a rescan.
    crate::providers::cli_auth::note_signed_in("grok-build");
    assert_eq!(
        cache.get().await.unwrap()["grok-build"]["authenticated"],
        true
    );
}

#[test]
fn discovery_probes_record_the_agents_sign_in_verdict() {
    use crate::providers::cli_auth;
    let home = tempfile::tempdir().unwrap();
    let ctx = cli_auth::AuthCtx {
        home: home.path().to_path_buf(),
        env: HashMap::new(),
        inherit_process_env: false,
    };
    let grok = crate::providers::find_agent("grok-build").unwrap();

    // A timeout says nothing about the sign-in.
    let _ = note_probe_verdict::<()>(
        "grok-build",
        Err(anyhow::anyhow!("grok timed out during model discovery")),
    );
    assert!(!cli_auth::sign_in_rejected(grok, &ctx));

    // Grok's answer to `session/new` when its session is gone.
    let _ = note_probe_verdict::<()>(
        "grok-build",
        Err(anyhow::anyhow!(
            "ACP error -32000: Authentication required — no auth method id provided"
        )),
    );
    assert!(cli_auth::sign_in_rejected(grok, &ctx));

    // A session that opens means it's signed in again.
    let _ = note_probe_verdict("grok-build", Ok(Vec::<()>::new()));
    assert!(!cli_auth::sign_in_rejected(grok, &ctx));
}

#[tokio::test]
async fn http_health_endpoint_returns_cached_snapshot() {
    // We only touch http_health_cache.
    let state = test_app_state().await;
    let mut snap = HashMap::new();
    snap.insert(
        "openai".to_string(),
        HealthSnapshot::Ok {
            latency_ms: 99,
            model_count: Some(12),
        },
    );
    snap.insert("perplexity".to_string(), HealthSnapshot::NoKey);
    state.http_health_cache.set(snap).await;

    let app = router().with_state(state);
    let body = get_json(&app, "/providers/health").await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["providers"]["openai"]["kind"], "ok");
    assert_eq!(body["providers"]["openai"]["latency_ms"], 99);
    assert_eq!(body["providers"]["perplexity"]["kind"], "no_key");
}

#[tokio::test]
async fn agent_scan_cache_returns_primed_value_without_rescan() {
    let cache = AgentScanCache::default();
    let mut primed = HashMap::new();
    primed.insert(
        "test-agent".to_string(),
        json!({ "id": "test-agent", "installed": true }),
    );
    cache.set(primed.clone()).await;
    let read = cache.get().await.expect("cache should be populated");
    assert_eq!(read.len(), 1);
    assert_eq!(read.get("test-agent"), primed.get("test-agent"));
}

#[tokio::test]
async fn agent_scan_cache_invalidate_clears() {
    let cache = AgentScanCache::default();
    cache.set(HashMap::new()).await;
    assert!(cache.get().await.is_some());
    cache.invalidate().await;
    assert!(cache.get().await.is_none());
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn scan_endpoint_caches_repeated_calls() {
    // The scan runs the Python probe, which starts in the helper folder.
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _home = crate::test_support::PinnedFleetifyHome::new();
    let cache = AgentScanCache::default();
    // Cold call populates the cache.
    let cold = scan_all_agents().await;
    cache.set(cold.clone()).await;
    let warm = cache.get().await.expect("cache should be hot");
    assert_eq!(cold, warm, "cached and fresh scans must match shape");
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn scan_all_agents_returns_one_entry_per_cli_provider() {
    // The scan runs the Python probe, which starts in the helper folder.
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _home = crate::test_support::PinnedFleetifyHome::new();
    let snapshot = scan_all_agents().await;
    let cli_count = crate::providers::CATALOG
        .iter()
        .filter(|p| matches!(p.kind, crate::providers::ProviderKind::Cli))
        .count();
    assert_eq!(snapshot.len(), cli_count);
    for spec in crate::providers::list_cli_agents() {
        assert!(snapshot.contains_key(spec.id), "missing {}", spec.id);
    }
}

#[test]
fn remote_catalog_prewarm_set_excludes_live_probe_agents_and_covers_remote_sources() {
    let ids = remote_catalog_prewarm_ids();
    // Live-probe CLI agents resolve their lineup from a local CLI/ACP call
    // (the match arms in `discover_agent_models`), not fleetify.dev/api — so
    // they must NOT be in the remote-catalog prewarm set.
    for a in [
        "opencode",
        "cursor-cli",
        "grok-build",
        "github-copilot",
        "hermes-agent",
        "antigravity-cli",
    ] {
        assert!(
            !ids.contains(&a),
            "{a} is discovered via a live probe and must be excluded from the remote prewarm"
        );
    }
    // Baked CLI agents (no live probe → fall through to fetch_remote_catalog)
    // and the HTTP API providers DO source their lineup from the remote
    // catalog, so they must be prewarmed.
    for p in [
        "claude-code",
        "codex-cli",
        "kimi-code",
        "openai",
        "anthropic",
    ] {
        assert!(
            ids.contains(&p),
            "{p} sources from the remote catalog and must be prewarmed"
        );
    }
}

/// Onboarding's buckets are cut from the Settings scan, so the two can't
/// disagree (they did: onboarding probed `kimi-code` and
/// `antigravity-cli`, binaries that don't exist).
#[test]
fn providers_scan_payload_mirrors_the_agent_scan() {
    let mut agents = HashMap::new();
    agents.insert(
            "kimi-code".to_string(),
            json!({"installed": true, "authenticated": true, "path": "/usr/bin/kimi", "login_kind": "browser"}),
        );
    agents.insert(
        "antigravity-cli".to_string(),
        json!({"installed": true, "authenticated": false, "path": "/home/u/.local/bin/agy"}),
    );
    let v = providers_scan_payload(&agents, json!({"running": false}));
    assert_eq!(v["kimi_code"]["installed"], true);
    assert_eq!(v["kimi_code"]["authenticated"], true);
    assert_eq!(v["kimi_code"]["path"], "/usr/bin/kimi");
    // Onboarding signs agents in the same way Settings does.
    assert_eq!(v["kimi_code"]["login_kind"], "browser");
    assert_eq!(v["antigravity_cli"]["installed"], true);
    assert_eq!(v["antigravity_cli"]["authenticated"], false);
    // Every CLI agent has a bucket, scanned or not.
    for spec in crate::providers::list_cli_agents() {
        let key = spec.id.replace('-', "_");
        let bucket = v
            .get(&key)
            .unwrap_or_else(|| panic!("missing bucket {key}"));
        assert!(bucket["installed"].is_boolean());
        assert!(bucket["authenticated"].is_boolean());
    }
    assert_eq!(v["claude_code"]["installed"], false);
    assert!(v.get("ollama").is_some());
    assert!(v.get("env_keys").is_some());
}

#[tokio::test]
async fn agent_auth_status_answers_for_one_agent() {
    let Json(v) = agent_auth_status(
        Path("claude-code".to_string()),
        Query(AuthQuery { account_id: None }),
    )
    .await
    .expect("known agent");
    assert_eq!(v["id"], "claude-code");
    assert!(v["installed"].is_boolean() && v["authenticated"].is_boolean());
    assert!(agent_auth_status(
        Path("not-an-agent".to_string()),
        Query(AuthQuery { account_id: None }),
    )
    .await
    .is_err());
}

#[tokio::test]
async fn agent_scan_cache_goes_stale() {
    let cache = AgentScanCache::default();
    cache.set(HashMap::new()).await;
    assert!(cache.get_fresh(Duration::from_secs(60)).await.is_some());
    assert!(cache.get_fresh(Duration::ZERO).await.is_none());
    // Auto routing still gets the stale scan.
    assert!(cache.get().await.is_some());
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn scan_rows_carry_login_kind_and_whether_sign_in_is_required() {
    // The scan runs the Python probe, which starts in the helper folder.
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _home = crate::test_support::PinnedFleetifyHome::new();
    let snapshot = scan_all_agents().await;
    assert_eq!(snapshot["opencode"]["auth_required"], false);
    assert_eq!(snapshot["claude-code"]["auth_required"], true);
    assert_eq!(snapshot["claude-code"]["login_kind"], "browser");
    assert_eq!(snapshot["antigravity-cli"]["login_kind"], "browser");
    assert_eq!(snapshot["hermes-agent"]["login_kind"], "provider_key");
    assert_eq!(
        snapshot["hermes-agent"]["key_providers"][0]["id"],
        "openrouter"
    );
    assert_eq!(snapshot["antigravity-sdk"]["login_kind"], "api_key");
    assert!(snapshot["opencode"]["login_kind"].is_null());
    assert_eq!(snapshot["claude-code"]["login_hint"], "claude auth login");
}

#[test]
fn prettify_model_label_title_cases_the_tail_segment() {
    assert_eq!(prettify_model_label("opencode/big-pickle"), "Big Pickle");
    assert_eq!(
        prettify_model_label("opencode/deepseek-v4-flash-free"),
        "Deepseek V4 Flash Free"
    );
    // No slash → whole id is title-cased.
    assert_eq!(prettify_model_label("composer-2.5"), "Composer 2.5");
}

#[tokio::test]
async fn discover_agent_models_returns_empty_for_unknown_agent() {
    // discover_agent_models now returns (models, current); an unknown agent
    // yields no models and no configured-model id.
    let (models, current) = discover_agent_models("totally-unknown", "").await;
    assert!(models.is_empty());
    assert!(current.is_none());
}

#[test]
fn resolve_install_hint_picks_os_specific_when_set() {
    let p = crate::providers::CATALOG
        .iter()
        .find(|p| p.id == "ollama")
        .unwrap();
    let resolved = resolve_install_hint(p);
    if cfg!(windows) {
        assert!(resolved.contains("winget"), "got {resolved}");
    } else if cfg!(target_os = "macos") {
        assert!(resolved.contains("brew"), "got {resolved}");
    } else {
        assert!(resolved.contains("curl"), "got {resolved}");
    }
}

#[test]
fn resolve_install_hint_falls_back_to_static_when_unset() {
    let p = crate::providers::CATALOG
        .iter()
        .find(|p| p.id == "claude-code")
        .unwrap();
    // CLI agents have install_hints: None, so the resolver falls back
    // to the single install_hint string (npm install -g …).
    assert_eq!(resolve_install_hint(p), p.install_hint);
    assert!(p.install_hint.contains("npm"));
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn python_module_probe_returns_installed_for_stdlib_module() {
    // The probe reads FLEETIFY_EMBEDDED_PYTHON, which other tests set
    // under the crate's env lock: hold it across the probe's awaits.
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // The probe runs in the helper folder, under FLEETIFY_HOME.
    let _home = crate::test_support::PinnedFleetifyHome::new();
    let py_works = ["python3", "python", "py"].iter().any(|name| {
        fleetify_core::process::command(name)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    });
    if !py_works {
        eprintln!("skipping: no working python on PATH");
        return;
    }
    let result = cli_auth::python_module_installed("json").await;
    assert!(
        result.installed,
        "json (stdlib) must import successfully when Python is present"
    );
    assert!(result.path.is_some(), "python path should be reported");
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn python_module_probe_returns_not_installed_for_bogus_module() {
    // As above: the probe reads FLEETIFY_EMBEDDED_PYTHON.
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // The probe runs in the helper folder, under FLEETIFY_HOME.
    let _home = crate::test_support::PinnedFleetifyHome::new();
    let py_works = ["python3", "python", "py"].iter().any(|name| {
        fleetify_core::process::command(name)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    });
    if !py_works {
        eprintln!("skipping: no working python on PATH");
        return;
    }
    let result = cli_auth::python_module_installed("definitely_not_a_real_module_2026").await;
    assert!(!result.installed, "bogus module must not import");
    assert!(
        result.path.is_some(),
        "python is still installed, only the module is missing"
    );
}

#[test]
fn parse_openrouter_models_maps_and_sorts() {
    let body = json!({
        "data": [
            { "id": "openai/gpt-4o", "name": "OpenAI: GPT-4o", "context_length": 128000 },
            { "id": "anthropic/claude-sonnet-4", "name": "Anthropic: Claude Sonnet 4", "context_length": 200000 },
            { "id": "no-context/model", "name": "No Context" }
        ]
    });
    let out = parse_openrouter_models(&body);
    assert_eq!(out.len(), 3);
    // Sorted by id: anthropic < no-context < openai.
    assert_eq!(out[0].id, "anthropic/claude-sonnet-4");
    assert_eq!(out[0].label, "Anthropic: Claude Sonnet 4");
    assert_eq!(out[0].ctx.as_deref(), Some("200K"));
    assert_eq!(out[2].id, "openai/gpt-4o");
    assert_eq!(out[2].ctx.as_deref(), Some("128K"));
    // Missing context_length → ctx is None.
    assert_eq!(out[1].id, "no-context/model");
    assert_eq!(out[1].ctx, None);
}

#[test]
fn parse_openrouter_models_handles_missing_or_bad_payload() {
    assert!(parse_openrouter_models(&json!({})).is_empty());
    assert!(parse_openrouter_models(&json!({ "data": "nope" })).is_empty());
    // An entry without an id is skipped.
    assert!(parse_openrouter_models(&json!({ "data": [{ "name": "x" }] })).is_empty());
}

#[test]
fn parse_grok_models_maps_id_and_context() {
    let body = serde_json::json!({
        "object": "list",
        "data": [
            { "id": "grok-4.3", "object": "model", "owned_by": "xai", "context_length": 1_000_000 },
            { "id": "grok-build-0.1", "object": "model", "owned_by": "xai", "context_length": 256_000 }
        ]
    });
    let out = parse_grok_models(&body);
    assert_eq!(out.len(), 2);
    // sorted by id → grok-4.3, then grok-build-0.1
    assert_eq!(out[0].id, "grok-4.3");
    assert_eq!(out[0].ctx.as_deref(), Some("1M"));
    assert_eq!(out[1].id, "grok-build-0.1");
    assert_eq!(out[1].ctx.as_deref(), Some("256K"));
}

#[test]
fn parses_ollama_tags_into_models() {
    let body = serde_json::json!({ "models": [
        { "name": "gpt-oss:120b", "model": "gpt-oss:120b", "size": 1, "details": { "parameter_size": "120B" } },
        { "name": "qwen3-coder:480b", "model": "qwen3-coder:480b", "size": 2 }
    ]});
    let models = parse_ollama_tags_models(&body);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "gpt-oss:120b");
    assert_eq!(models[0].label, "gpt-oss:120b");
}

#[test]
fn parses_ollama_tags_empty_to_empty() {
    assert!(parse_ollama_tags_models(&serde_json::json!({})).is_empty());
}

#[tokio::test]
async fn ollama_suggestions_are_separate_from_installed_model_discovery() {
    let models = parse_remote_catalog(&json!({
        "provider": { "models": [
            {
                "id": "qwen3-vl",
                "label": "Qwen3-VL",
                "tags": ["2b", "4b"],
                "tool_call": true,
                "reasoning": true,
                "modalities": { "input": ["text", "image"], "output": ["text"] },
                "priority": 20
            },
            {
                "id": "nomic-embed-text",
                "modalities": { "input": ["text"], "output": ["embedding"] }
            },
            { "id": "retired", "active": false }
        ] }
    }));
    let cached = serde_json::to_string(&models).unwrap();
    let models = serde_json::from_str(&cached).unwrap();
    let previous = remote_catalog_cache()
        .write()
        .await
        .insert("ollama".into(), (Instant::now(), models));

    let Json(suggestions) = list_ollama_suggestions().await;
    let Json(discovery) = list_provider_models(
        Path("ollama".into()),
        Query(ModelsQuery {
            cwd: None,
            refresh: Some(1),
        }),
    )
    .await;

    let mut cache = remote_catalog_cache().write().await;
    if let Some(previous) = previous {
        cache.insert("ollama".into(), previous);
    } else {
        cache.remove("ollama");
    }

    assert_eq!(discovery, json!({ "id": "ollama", "models": [] }));
    assert_eq!(suggestions["models"].as_array().unwrap().len(), 2);
    let model = &suggestions["models"][0];
    assert_eq!(model["id"], "qwen3-vl");
    assert_eq!(model["tags"], json!(["2b", "4b"]));
    assert_eq!(model["tool_call"], true);
    assert_eq!(model["reasoning"], true);
    assert_eq!(model["modalities"]["input"], json!(["text", "image"]));
    assert_eq!(model["priority"], 20);
    let embedding = &suggestions["models"][1];
    assert_eq!(embedding["modalities"]["output"], json!(["embedding"]));
    assert!(embedding.get("tags").is_none());
}

#[tokio::test]
async fn cf_verify_workers_ai_active_token_and_account_is_valid() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/client/v4/user/tokens/verify"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": { "id": "t1", "status": "active" }, "success": true
        })))
        .mount(&server)
        .await;
    // Native Workers AI model catalog — 200/success proves the token has
    // Workers AI read on this account (no inference is run). Workers AI
    // tokens can't list accounts, so the account id is supplied by hand
    // and validated here instead of via `GET /accounts`.
    Mock::given(method("GET"))
        .and(path("/client/v4/accounts/acc_123/ai/models/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": [ { "id": "m1", "name": "@cf/meta/llama" } ], "success": true
        })))
        .mount(&server)
        .await;

    let out = super::cf_verify_workers_ai(&server.uri(), "tok", "acc_123").await;
    assert!(out.valid);
    assert!(out.error.is_none());
}

#[tokio::test]
async fn cf_verify_workers_ai_inactive_token_is_invalid() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/client/v4/user/tokens/verify"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": { "status": "disabled" }, "success": true
        })))
        .mount(&server)
        .await;
    let out = super::cf_verify_workers_ai(&server.uri(), "tok", "acc_123").await;
    assert!(!out.valid);
}

#[tokio::test]
async fn cf_verify_workers_ai_token_without_account_access_is_invalid() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/client/v4/user/tokens/verify"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": { "status": "active" }, "success": true
        })))
        .mount(&server)
        .await;
    // A wrong account id (or a token missing the Workers AI permission)
    // both 403 with code 10000 "Authentication error".
    Mock::given(method("GET"))
        .and(path("/client/v4/accounts/acc_123/ai/models/search"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "result": null, "success": false,
            "errors": [ { "code": 10000, "message": "Authentication error" } ]
        })))
        .mount(&server)
        .await;
    let out = super::cf_verify_workers_ai(&server.uri(), "tok", "acc_123").await;
    assert!(!out.valid);
    assert!(out.error.is_some());
}

#[tokio::test]
async fn cf_verify_workers_ai_requires_account_id() {
    // A blank account id is rejected before any network call is made.
    let out = super::cf_verify_workers_ai("http://127.0.0.1:1", "tok", "   ").await;
    assert!(!out.valid);
    assert!(out.error.is_some());
}

#[test]
fn provider_models_json_emits_present_omits_absent() {
    let models = vec![
        ProviderModel {
            id: "a/b".into(),
            label: "B".into(),
            ctx: Some("128K".into()),
            supports_effort: Some(true),
            group: Some("Agent API".into()),
            note: Some("Reasoning".into()),
            endpoint: Some("/v1/agent".into()),
            effort: Some(serde_json::json!({
                "kind": "levels", "levels": ["low", "high"], "default": "high"
            })),
            default: true,
            active: None,
            priority: Some(50),
            tags: None,
            tool_call: None,
            reasoning: None,
            modalities: None,
        },
        ProviderModel::basic("c/d".into(), "D".into(), None),
    ];
    let v = provider_models_json("openrouter", &models);
    assert_eq!(v["id"], "openrouter");
    // Present fields are serialized.
    assert_eq!(v["models"][0]["ctx"], "128K");
    assert_eq!(v["models"][0]["supports_effort"], true);
    assert_eq!(v["models"][0]["group"], "Agent API");
    assert_eq!(v["models"][0]["note"], "Reasoning");
    assert_eq!(v["models"][0]["endpoint"], "/v1/agent");
    // effort descriptor round-trips back out verbatim.
    assert_eq!(v["models"][0]["effort"]["kind"], "levels");
    assert_eq!(v["models"][0]["effort"]["default"], "high");
    // `default` is always emitted (plain bool, not omitted when false).
    assert_eq!(v["models"][0]["default"], true);
    // `priority` is emitted when present.
    assert_eq!(v["models"][0]["priority"], 50);
    // Absent optionals are omitted from the wire shape (not null).
    assert!(v["models"][1].get("ctx").is_none());
    assert!(v["models"][1].get("priority").is_none());
    assert!(v["models"][1].get("supports_effort").is_none());
    assert!(v["models"][1].get("group").is_none());
    assert!(v["models"][1].get("effort").is_none());
    assert_eq!(v["models"][1]["label"], "D");
    // `default` flows from `ProviderModel::basic` as false, still emitted.
    assert_eq!(v["models"][1]["default"], false);
}

#[test]
fn parse_cloudflare_models_keeps_only_text_generation() {
    let body = serde_json::json!({
        "success": true,
        "result": [
            { "name": "@cf/meta/llama-3.3-70b-instruct-fp8-fast", "task": { "name": "Text Generation" } },
            { "name": "@cf/baai/bge-base-en-v1.5", "task": { "name": "Text Embeddings" } },
            { "name": "@cf/openai/gpt-oss-120b", "task": { "name": "Text Generation" } },
            { "name": "@cf/black-forest-labs/flux-1-schnell", "task": { "name": "Text-to-Image" } },
        ],
    });
    let out = parse_cloudflare_models(&body);
    let ids: Vec<&str> = out.iter().map(|m| m.id.as_str()).collect();
    assert!(ids.contains(&"@cf/meta/llama-3.3-70b-instruct-fp8-fast"));
    assert!(ids.contains(&"@cf/openai/gpt-oss-120b"));
    // Non-text tasks (embeddings, image) are filtered out.
    assert_eq!(out.len(), 2);
    // Label is the id's last path segment.
    let m = out.iter().find(|m| m.id.ends_with("gpt-oss-120b")).unwrap();
    assert_eq!(m.label, "gpt-oss-120b");
    assert!(m.ctx.is_none());
}

#[test]
fn catalog_payload_includes_capability() {
    let payload = super::catalog_with_capabilities();
    let claude = payload.iter().find(|p| p["id"] == "claude-code").unwrap();
    assert_eq!(claude["permission"]["kind"], "modes");
    assert_eq!(claude["timing"]["permission"], "spawn");
    let codex = payload.iter().find(|p| p["id"] == "codex-cli").unwrap();
    assert_eq!(codex["permission"]["kind"], "approval_sandbox");
    let oc = payload.iter().find(|p| p["id"] == "opencode").unwrap();
    assert_eq!(oc["tool_matrix"]["supports_glob"], true);
    assert_eq!(oc["timing"]["effort"], "live");
    let px = payload.iter().find(|p| p["id"] == "perplexity").unwrap();
    assert_eq!(px["permission"]["kind"], "none");
}
