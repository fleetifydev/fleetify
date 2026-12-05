//! Models of CLI agents: live discovery, its cache and the startup warm-up.

use super::*;

type ModelList = Vec<(String, String)>; // (id, label)
/// Cache value: (fetched_at, models, current). `current` is the agent's
/// configured/active model id (Hermes only today) — surfaced so the renderer
/// can resolve & self-heal the `"default"` placeholder; `None` for agents that
/// don't report one.
type CachedModels = (Instant, ModelList, Option<String>);

const AGENT_MODELS_TTL: Duration = Duration::from_secs(120);

static AGENT_MODELS_CACHE: OnceLock<RwLock<HashMap<String, CachedModels>>> = OnceLock::new();

fn agent_models_cache() -> &'static RwLock<HashMap<String, CachedModels>> {
    AGENT_MODELS_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// `GET /agents/{id}/models` — discovered model catalog for a live-model CLI
/// agent (`opencode`, `cursor`, `github-copilot`, `hermes`). Always 200 with
/// `{ id, models: [{id,label}] }`; an empty list means discovery failed (agent
/// not installed, not logged in, or unsupported id) and the renderer keeps its
/// static fallback. `?refresh=1` bypasses the TTL cache.
pub(super) async fn list_agent_models(
    Path(id): Path<String>,
    Query(q): Query<ModelsQuery>,
) -> Json<Value> {
    let cwd = q.cwd.unwrap_or_default();
    let refresh = q.refresh.unwrap_or(0) == 1;

    if !refresh {
        if let Some((at, models, current)) = agent_models_cache().read().await.get(&id).cloned() {
            if at.elapsed() < AGENT_MODELS_TTL {
                return Json(models_json(&id, &models, &current));
            }
        }
    }

    let (models, current) = discover_agent_models(&id, &cwd).await;
    // Only cache non-empty results: a transient failure (logged out, agent
    // mid-update) shouldn't pin an empty list for the whole TTL window.
    if !models.is_empty() {
        agent_models_cache().write().await.insert(
            id.clone(),
            (Instant::now(), models.clone(), current.clone()),
        );
        return Json(models_json(&id, &models, &current));
    }
    // No live ACP/CLI discovery — either the agent is offline, or it's a
    // baked-lineup agent with no probe (claude/codex/kimi/agy). Fall
    // back to the remote catalog so the picker sources the real lineup instead
    // of the renderer's last-ditch CLI_MODELS. Rich shape (ctx + effort).
    let remote = fetch_remote_catalog(&id).await;
    Json(provider_models_json(&id, &remote))
}

fn models_json(id: &str, models: &ModelList, current: &Option<String>) -> Value {
    json!({
        "id": id,
        "current": current,
        "models": models
            .iter()
            .map(|(i, l)| json!({ "id": i, "label": l }))
            .collect::<Vec<_>>(),
    })
}

/// Record what a discovery probe showed about the agent's sign-in, for the
/// scan: these probes open an ACP session, which the agent refuses while it
/// isn't signed in, whatever its credential files say.
pub(super) fn note_probe_verdict<T>(id: &str, res: anyhow::Result<T>) -> anyhow::Result<T> {
    match &res {
        Ok(_) => cli_auth::note_signed_in(id),
        Err(e) if crate::bridges::acp::is_sign_in_error(&format!("{e:#}")) => {
            cli_auth::note_sign_in_rejected(id)
        }
        Err(_) => {}
    }
    res
}

/// Returns `(models, current)`. `current` is the agent's configured/active model
/// id and is only populated for Hermes (from its inventory) — see
/// [`crate::bridges::hermes::list_provider_models`].
pub(super) async fn discover_agent_models(id: &str, cwd: &str) -> (ModelList, Option<String>) {
    match id {
        "opencode" => (discover_opencode_models().await, None),
        "cursor-cli" => (
            note_probe_verdict(id, crate::bridges::cursor::list_models(cwd).await)
                .map(|ms| ms.into_iter().map(|m| (m.id, m.name)).collect())
                .unwrap_or_default(),
            None,
        ),
        "grok-build" => (
            note_probe_verdict(id, crate::bridges::grok_cli::list_models(cwd).await)
                .map(|ms| ms.into_iter().map(|m| (m.id, m.name)).collect())
                .unwrap_or_default(),
            None,
        ),
        "github-copilot" => (
            note_probe_verdict(id, crate::bridges::github_copilot::list_models(cwd).await)
                .unwrap_or_default(),
            None,
        ),
        "hermes-agent" => {
            // Prefer the full multi-provider catalog (every authenticated
            // provider) so the picker can offer a provider selector; fall back
            // to a live `session/new` probe (current provider only) when the
            // inventory read is unavailable (older Hermes, venv python missing).
            // The inventory also reports the configured model as `current`, used
            // to heal sessions persisted with the `"default"` placeholder.
            tracing::debug!(target: "hermes.discover", "discover hermes: provider inventory…");
            let (mut ms, current) = crate::bridges::hermes::list_provider_models()
                .await
                .unwrap_or_default();
            tracing::debug!(target: "hermes.discover", "discover hermes: inventory → {} models, current={current:?}", ms.len());
            if ms.is_empty() {
                tracing::debug!(target: "hermes.discover", "discover hermes: fallback session probe…");
                ms = crate::bridges::hermes::list_models(cwd)
                    .await
                    .unwrap_or_default();
                tracing::debug!(target: "hermes.discover", "discover hermes: session probe → {} models", ms.len());
            }
            (ms.into_iter().map(|m| (m.id, m.name)).collect(), current)
        }
        "pi-agent" => (
            note_probe_verdict(id, crate::bridges::pi::list_models(cwd).await)
                .map(|ms| ms.into_iter().map(|m| (m.id, m.name)).collect())
                .unwrap_or_default(),
            None,
        ),
        // Every agent the generic ACP bridge drives: a throwaway session's
        // model list (refused while signed out, which the scan notes).
        _ => match crate::bridges::acp_agent::profile(id) {
            Some(profile) => (
                note_probe_verdict(
                    id,
                    crate::bridges::acp_agent::list_models(profile, cwd).await,
                )
                .map(|ms| ms.into_iter().map(|m| (m.id, m.name)).collect())
                .unwrap_or_default(),
                None,
            ),
            None => (Vec::new(), None),
        },
    }
}

/// Pre-warm the Hermes model cache at startup so the picker shows its real
/// per-provider catalog on first open instead of flashing the static
/// "Hermes (configured model)" placeholder while discovery runs (~1-2s cold).
/// Best-effort: an empty result just leaves the cache unset and the lazy
/// on-open fetch retries. Self-gates — returns fast when Hermes isn't installed
/// (no venv python / binary), so it's safe to always call at boot.
pub async fn prewarm_hermes_models() {
    let (models, current) = discover_agent_models("hermes-agent", "").await;
    if !models.is_empty() {
        let n = models.len();
        agent_models_cache().write().await.insert(
            "hermes-agent".to_string(),
            (Instant::now(), models, current),
        );
        tracing::debug!(target: "hermes.discover", "prewarmed {n} hermes models at startup");
    }
}

/// CLI agents whose model lineup comes from a live local probe (the match arms
/// in [`discover_agent_models`]) rather than the remote catalog. Excluded from
/// the remote-catalog prewarm — there is nothing on fleetify.dev/api to warm for
/// them (`hermes` is prewarmed separately via [`prewarm_hermes_models`]).
const LIVE_PROBE_AGENTS: &[&str] = &[
    "opencode",
    "cursor-cli",
    "grok-build",
    "github-copilot",
    "hermes-agent",
    "kilo-cli",
    "cline-cli",
    "qwen-code",
    "goose",
    "kiro-cli",
    "oh-my-pi",
    "openclaw",
    "pi-agent",
    "antigravity-cli",
];

/// Provider/agent ids whose model lineup is sourced from the remote catalog
/// (fleetify.dev/api → jsDelivr): every [`crate::providers::catalog::CATALOG`]
/// entry except the live-probe CLI agents. Pure (no I/O) so it's unit-testable.
pub(super) fn remote_catalog_prewarm_ids() -> Vec<&'static str> {
    crate::providers::catalog::CATALOG
        .iter()
        .map(|p| p.id)
        .filter(|id| !LIVE_PROBE_AGENTS.contains(id))
        .collect()
}

/// Pre-warm the remote model catalog (fleetify.dev/api) for every remote-sourced
/// provider/agent at startup, concurrently, so the model picker shows the live,
/// up-to-date lineup on first open instead of the embedded snapshot baseline
/// until the lazy on-open fetch returns. Best-effort: each fetch self-degrades
/// to an empty (briefly negative-cached) result on network failure, so this
/// never blocks boot and silently falls back to the snapshot when offline. Each
/// `fetch_remote_catalog` populates `REMOTE_CATALOG_CACHE`, which both the
/// `/providers/{id}/models` and (baked-agent) `/agents/{id}/models` endpoints
/// read through.
pub async fn prewarm_remote_catalog() {
    // Record the pointer BEFORE warming, so the first user-triggered probe
    // compares against the identity these payloads actually came from. Without
    // it the first probe reads as "unknown provenance" and re-pulls every
    // provider for nothing on each app start.
    let _ = revalidate_remote_catalog(true).await;
    let ids = remote_catalog_prewarm_ids();
    let total = ids.len();
    let warmed = futures_util::future::join_all(ids.into_iter().map(fetch_remote_catalog))
        .await
        .iter()
        .filter(|models| !models.is_empty())
        .count();
    tracing::debug!(
        target: "catalog.prewarm",
        "prewarmed remote catalog: {warmed}/{total} providers populated at startup"
    );
}

/// `opencode models` prints one model id per line (e.g. `opencode/big-pickle`,
/// `antigravity-manager/claude-sonnet-4-6`). The ids match what the ACP
/// session reports, so they're usable verbatim; the label is derived from the
/// segment after the last `/`.
async fn discover_opencode_models() -> ModelList {
    let bin =
        cli_auth::resolve_bin("opencode", "opencode").unwrap_or_else(|| "opencode".to_string());
    // npm ships a `.cmd` shim on Windows. It too is spawned as itself: Rust
    // runs a `.cmd` or `.bat` through cmd.exe with the escaping a batch file
    // needs (`spawn::argv_for`).
    let mut cmd = tokio_command(&bin);
    cmd.arg("models");
    let out = match tokio::time::timeout(Duration::from_secs(15), cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => o,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.contains('/'))
        .map(|id| (id.to_string(), prettify_model_label(id)))
        .collect()
}

/// Turn a slash/dash model id into a title-cased label for the picker
/// (`opencode/deepseek-v4-flash-free` → `Deepseek V4 Flash Free`).
pub(super) fn prettify_model_label(id: &str) -> String {
    let tail = id.rsplit('/').next().unwrap_or(id);
    tail.split('-')
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
