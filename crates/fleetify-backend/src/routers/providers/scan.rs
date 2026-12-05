//! Agent and provider scans: CLI presence and sign-in, the Ollama probe.

use super::*;

/// Shared scanner used by the HTTP endpoints, Auto routing and the startup
/// warm-up. Returns a JSON-serializable map keyed by provider id. Every agent
/// is probed at once: Claude Code and Codex answer through their own status
/// commands (~0.2 s each), the rest from disk. `providers::cli_auth` holds
/// the rules, so every surface gets the same answer.
pub async fn scan_all_agents() -> HashMap<String, Value> {
    let ctx = cli_auth::AuthCtx::system();
    let ctx = &ctx;
    let rows = futures_util::future::join_all(crate::providers::list_cli_agents().into_iter().map(
        |spec| async move {
            let path = cli_auth::detect_install(spec).await;
            let installed = path.is_some();
            let authenticated = cli_auth::agent_signed_in(spec, path.as_deref(), ctx).await;
            crate::services::telemetry::emitters::emit_agent_detected(
                spec.id,
                installed,
                authenticated,
            )
            .await;
            let login = cli_auth::login_spec(spec.id);
            // The providers a key-based sign-in offers (Hermes).
            let key_providers: Vec<Value> = match login.map(|l| l.kind) {
                Some(cli_auth::LoginKind::ProviderKey) => cli_auth::HERMES_KEY_PROVIDERS
                    .iter()
                    .map(|(id, label)| json!({ "id": id, "label": label }))
                    .collect(),
                _ => Vec::new(),
            };
            (
                spec.id.to_string(),
                json!({
                    "id": spec.id,
                    "display_name": spec.display_name,
                    "installed": installed,
                    "authenticated": authenticated,
                    // False for agents that work without a sign-in (OpenCode's
                    // free models): "not signed in" is then not a problem.
                    "auth_required": cli_auth::sign_in_required(spec.id),
                    "path": path,
                    "install_hint": resolve_install_hint(spec),
                    // Spelled with the full path when the binary isn't on
                    // the PATH, so the command works as shown.
                    "login_hint": cli_auth::terminal_login_hint(spec, path.as_deref()),
                    // How Fleetify signs it in: "browser" | "api_key" |
                    // "provider_key"; null when it needs no sign-in.
                    "login_kind": login.map(|l| l.kind),
                    "key_providers": key_providers,
                }),
            )
        },
    ))
    .await;
    rows.into_iter().collect()
}

#[derive(Deserialize)]
pub(super) struct AuthQuery {
    #[serde(default)]
    pub(super) account_id: Option<String>,
}

/// GET /agents/{id}/auth?account_id= — is this one agent installed and
/// signed in, for that account (System when absent)? A running sign-in polls
/// it, so it checks just this agent rather than rescanning all of them.
pub(super) async fn agent_auth_status(
    Path(id): Path<String>,
    Query(q): Query<AuthQuery>,
) -> Result<Json<Value>, crate::routers::ApiError> {
    let spec = crate::providers::find_agent(&id)
        .ok_or_else(|| crate::routers::ApiError::NotFound(format!("unknown CLI agent {id}")))?;
    let installed = cli_auth::detect_install(spec).await.is_some();
    let authenticated = installed
        && crate::services::accounts::account_signed_in(spec.id, q.account_id.as_deref()).await;
    Ok(Json(json!({
        "id": spec.id,
        "installed": installed,
        "authenticated": authenticated,
    })))
}

/// How long a scan stays fresh. Signing in or out happens outside Fleetify
/// too (a terminal, another app), so a stale "Sign in" must heal on its own.
pub const AGENT_SCAN_MAX_AGE: Duration = Duration::from_secs(30);

/// The agent scan: from the cache while it's fresh, else a new scan that
/// refills it. `force` skips the cache (Refresh, a finished login).
pub async fn agent_scan(cache: &AgentScanCache, force: bool) -> HashMap<String, Value> {
    if !force {
        if let Some(snapshot) = cache.get_fresh(AGENT_SCAN_MAX_AGE).await {
            return snapshot;
        }
    }
    let fresh = scan_all_agents().await;
    cache.set(fresh.clone()).await;
    with_sign_in_verdicts(fresh)
}

/// Cache-aware CLI agent scan handler. `?refresh=1` forces a re-scan, for
/// install / login / manual flows. Drives Settings → Agents tiles + the New
/// Agent dialog detection chips.
pub(super) async fn scan_agents_cached(
    State(state): State<AppState>,
    Query(q): Query<ScanQuery>,
) -> Json<Value> {
    let force = matches!(q.refresh, Some(n) if n != 0);
    let snapshot = agent_scan(&state.agent_scan_cache, force).await;
    Json(Value::Object(snapshot.into_iter().collect()))
}

/// Well-known absolute install paths for the `ollama` binary, per OS. Pure so
/// it is unit-testable without a real install. The official installers drop
/// the binary at these fixed locations, which a Finder/Explorer-launched
/// process may not carry on its PATH — same reason the CLI bridges keep a
/// `resolve_*_bin` list.
pub(super) fn ollama_bin_candidates() -> Vec<PathBuf> {
    #[allow(unused_mut)]
    let mut c: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        c.push(PathBuf::from("/usr/local/bin/ollama"));
        c.push(PathBuf::from("/opt/homebrew/bin/ollama"));
        // Ollama.app ships the CLI inside the bundle; the /usr/local/bin
        // symlink is only created on first launch, so check the bundle too.
        c.push(PathBuf::from(
            "/Applications/Ollama.app/Contents/Resources/ollama",
        ));
        if let Ok(home) = std::env::var("HOME") {
            c.push(PathBuf::from(home).join("Applications/Ollama.app/Contents/Resources/ollama"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        c.push(PathBuf::from("/usr/local/bin/ollama"));
        c.push(PathBuf::from("/usr/bin/ollama"));
        if let Ok(home) = std::env::var("HOME") {
            c.push(PathBuf::from(home).join(".local/bin/ollama"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            c.push(PathBuf::from(&local).join(r"Programs\Ollama\ollama.exe"));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            c.push(PathBuf::from(&pf).join(r"Ollama\ollama.exe"));
        }
    }
    c
}

/// Whether the `ollama` CLI is present on this machine — PATH first (which
/// resolves `ollama.exe` on Windows), then the well-known install locations
/// above. Instant and deterministic, unlike the daemon's HTTP probe, so it
/// reports "installed" even when the daemon is stopped or merely slow to
/// answer the scan's 2 s probe.
fn ollama_cli_present() -> bool {
    which::which("ollama").is_ok() || ollama_bin_candidates().iter().any(|p| p.exists())
}

/// `installed` for the Ollama scan row: a reachable daemon proves the install
/// (even a remote `$OLLAMA_HOST` box); otherwise fall back to the local CLI
/// being present on disk.
pub(super) fn ollama_installed(running: bool, cli_present: bool) -> bool {
    running || cli_present
}

/// Probe an Ollama daemon. Base URL is parameterized so callers can
/// point at a LAN box (`http://192.168.1.50:11434`) when the user has
/// configured `ProvidersConfig.ollama_base_url`. With no explicit value it
/// falls back to `$OLLAMA_HOST`, then the IPv4 loopback default — see
/// `fleetify_core::resolve_ollama_base_url` for why not `localhost`.
///
/// Returns `{ running, installed, models, base_url }`. `running` is the live
/// daemon probe; `installed` is the durable signal (daemon reachable OR the
/// `ollama` CLI on disk) the onboarding picker buckets on, so an installed-but-
/// stopped Ollama isn't mislabelled "Installable".
async fn check_ollama(base_url: Option<&str>) -> Value {
    let base = fleetify_core::resolve_ollama_base_url(
        base_url,
        std::env::var("OLLAMA_HOST").ok().as_deref(),
    );
    let base = base.as_str();
    // Resolved once up front so every "daemon down" exit still reports an
    // accurate install state from the on-disk CLI.
    let cli_present = ollama_cli_present();
    let down = |base: &str| json!({ "running": false, "installed": ollama_installed(false, cli_present), "models": [], "base_url": base });
    let url = format!("{}/api/tags", base.trim_end_matches('/'));
    // A local daemon is reached with no proxy, so the key never crosses one.
    let client = match fleetify_core::tls::client_builder_for(base)
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(c) => c,
        Err(_) => return down(base),
    };
    // Optional saved key for a secured/reverse-proxied daemon; keyless
    // localhost works unchanged (no cached key ⇒ no header).
    let mut req = client.get(&url);
    if let Some(k) = crate::providers::keys::get_key("ollama") {
        req = req.header("Authorization", format!("Bearer {k}"));
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(_) => return down(base),
    };
    if !resp.status().is_success() {
        return down(base);
    }
    let body: Value = match resp.json().await {
        Ok(v) => v,
        Err(_) => return down(base),
    };
    let models: Vec<String> = body
        .get("models")
        .and_then(|m| m.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(String::from))
                .take(10)
                .collect()
        })
        .unwrap_or_default();
    json!({ "running": true, "installed": true, "models": models, "base_url": base })
}

/// Onboarding's `/providers/scan` payload: one `{installed, authenticated,
/// path}` bucket per CLI agent, keyed by the id with `-` → `_`
/// (`claude-code` → `claude_code`), plus Ollama and the env-key inventory.
/// The buckets are cut from the same scan Settings → Agents reads, so
/// onboarding and Settings can't disagree.
pub(super) fn providers_scan_payload(agents: &HashMap<String, Value>, ollama: Value) -> Value {
    let mut out = serde_json::Map::new();
    for spec in crate::providers::list_cli_agents() {
        let row = agents.get(spec.id);
        let flag = |key: &str| {
            row.and_then(|r| r.get(key))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let field = |key: &str| row.and_then(|r| r.get(key)).cloned().unwrap_or(Value::Null);
        out.insert(
            spec.id.replace('-', "_"),
            json!({
                "installed": flag("installed"),
                "authenticated": flag("authenticated"),
                "path": field("path"),
                "login_kind": field("login_kind"),
                "key_providers": field("key_providers"),
                // The command a `command`-kind agent signs in with.
                "login_hint": field("login_hint"),
            }),
        );
    }
    out.insert("ollama".into(), ollama);
    out.insert(
        "env_keys".into(),
        json!({
            "anthropic": std::env::var("ANTHROPIC_API_KEY").is_ok(),
            "openai": std::env::var("OPENAI_API_KEY").is_ok(),
            "groq": std::env::var("GROQ_API_KEY").is_ok(),
        }),
    );
    Value::Object(out)
}

pub(super) async fn scan_providers(
    State(state): State<AppState>,
    Query(q): Query<ScanQuery>,
) -> Json<Value> {
    // The legacy scan endpoint doesn't have access to ProvidersConfig
    // (it lives in the Tauri shell's fleet.config.json, not the
    // backend's AppState), so Ollama falls back to the localhost default
    // here. The new `providers_ollama_probe` IPC honours the user's
    // configured URL for the Settings surface. `?refresh=1` rescans, for
    // the check after a sign-in.
    let force = matches!(q.refresh, Some(n) if n != 0);
    let (agents, ollama) = tokio::join!(
        agent_scan(&state.agent_scan_cache, force),
        check_ollama(None)
    );
    Json(providers_scan_payload(&agents, ollama))
}

/// Faithful with `app/utils/models.py` MODEL_CATALOG_BY_PROVIDER — the
/// new-chat picker's source of truth. Newest-most-capable → fastest →
/// legacy within each provider, top-down by recency.
pub(super) async fn list_models() -> Json<Value> {
    Json(json!({
        "providers": [
            {
                "id": "claude-code",
                "label": "Claude Code",
                "models": [
                    {"id": "claude-opus-4-7",           "label": "Opus 4.7",      "ctx": "200K"},
                    {"id": "claude-opus-4-7[1m]",       "label": "Opus 4.7 (1M)", "ctx": "1M"},
                    {"id": "claude-opus-4-6",           "label": "Opus 4.6",      "ctx": "200K"},
                    {"id": "claude-sonnet-4-6",         "label": "Sonnet 4.6",    "ctx": "200K"},
                    {"id": "claude-haiku-4-5-20251001", "label": "Haiku 4.5",     "ctx": "200K"},
                    {"id": "claude-3-7-sonnet-latest",  "label": "Sonnet 3.7",    "ctx": "200K", "note": "Legacy"},
                    {"id": "claude-3-5-sonnet-latest",  "label": "Sonnet 3.5",    "ctx": "200K", "note": "Legacy"},
                    {"id": "claude-3-5-haiku-latest",   "label": "Haiku 3.5",     "ctx": "200K", "note": "Legacy"},
                    {"id": "claude-3-opus-latest",      "label": "Opus 3",        "ctx": "200K", "note": "Legacy"},
                ]
            },
            {
                "id": "codex-cli",
                "label": "Codex",
                "models": [
                    {"id": "gpt-5.5",   "label": "GPT-5.5",   "ctx": "200K"},
                    {"id": "gpt-5.4",   "label": "GPT-5.4",   "ctx": "200K"},
                    {"id": "gpt-5.2",   "label": "GPT-5.2",   "ctx": "200K"},
                    {"id": "codex-mini","label": "Codex mini","ctx": "200K"},
                ]
            },
            {
                "id": "openai",
                "label": "OpenAI",
                "models": [
                    {"id": "o3",          "label": "o3",          "ctx": "200K"},
                    {"id": "o3-mini",     "label": "o3 mini",     "ctx": "200K"},
                    {"id": "o4-mini",     "label": "o4 mini",     "ctx": "200K"},
                    {"id": "o1",          "label": "o1",          "ctx": "200K", "note": "Legacy"},
                    {"id": "o1-mini",     "label": "o1 mini",     "ctx": "128K", "note": "Legacy"},
                    {"id": "gpt-4o",      "label": "GPT-4o",      "ctx": "128K"},
                    {"id": "gpt-4o-mini", "label": "GPT-4o mini", "ctx": "128K"},
                    {"id": "gpt-4-turbo", "label": "GPT-4 Turbo", "ctx": "128K", "note": "Legacy"},
                    {"id": "gpt-4",       "label": "GPT-4",       "ctx": "8K",   "note": "Legacy"},
                    {"id": "gpt-3.5-turbo","label": "GPT-3.5 Turbo","ctx":"16K", "note": "Legacy"},
                ]
            }
        ]
    }))
}
