//! Models of HTTP providers: live `/models` discovery per provider, else the
//! remote catalog.

use super::*;
use crate::services::model_catalog::{read_live_cache, write_live_cache};

// ── Dynamic HTTP-provider model discovery ──────────────────────────────
// OpenRouter exposes hundreds of models behind one OpenAI-compatible
// endpoint — far too many to curate statically. This endpoint fetches the
// live list from the provider's public `/models` route so the composer's
// picker (with its search box) can browse the full catalog. TTL is longer
// than the per-agent cache: the OpenRouter catalog changes slowly and the
// payload is large.

// ── Dynamic HTTP-provider model discovery ──────────────────────────────
// OpenRouter exposes hundreds of models behind one OpenAI-compatible
// endpoint — far too many to curate statically. This endpoint fetches the
// live list from the provider's public `/models` route so the composer's
// picker (with its search box) can browse the full catalog. TTL is longer
// than the per-agent cache: the OpenRouter catalog changes slowly and the
// payload is large.

const PROVIDER_MODELS_TTL: Duration = Duration::from_secs(600);

static PROVIDER_MODELS_CACHE: OnceLock<RwLock<HashMap<String, (Instant, ProviderModelList)>>> =
    OnceLock::new();

fn provider_models_cache() -> &'static RwLock<HashMap<String, (Instant, ProviderModelList)>> {
    PROVIDER_MODELS_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// The providers with a live `/models` call ([`discover_provider_models`]).
/// Their last live list is kept on disk (`models-cache/providers/<id>.json`)
/// for the next start; every other provider's lineup is the remote catalog,
/// which keeps its own copy.
const LIVE_LIST_PROVIDERS: &[&str] = &[
    "openrouter",
    "cloudflare-workers-ai",
    "grok",
    "ollama-cloud",
];

/// The folder under `models-cache/` those lists are kept in.
const PROVIDER_LIST_DIR: &str = "providers";

/// The `/providers/{id}/models` route: [`list_provider_models`], answered
/// first from a list already known when the request asks `?cached=1` (the
/// renderer's startup preload).
pub(super) async fn provider_models_route(
    path: Path<String>,
    query: Query<ModelsQuery>,
    Query(cached): Query<CachedQuery>,
) -> Json<Value> {
    if cached.on() && query.refresh.unwrap_or(0) != 1 && path.0 != "ollama" {
        if let Some(models) = known_provider_models(&path.0).await {
            return Json(provider_models_json(&path.0, &models));
        }
    }
    list_provider_models(path, query).await
}

/// A list already known for `id`: the cached one, past its TTL or not, else
/// the live list an earlier start kept on disk. One past its TTL, or kept on
/// disk, is refreshed behind the answer.
async fn known_provider_models(id: &str) -> Option<ProviderModelList> {
    if let Some((at, models)) = provider_models_cache().read().await.get(id).cloned() {
        if at.elapsed() >= PROVIDER_MODELS_TTL {
            refresh_provider_models(id.to_string());
        }
        return Some(models);
    }
    let models = last_live_list(id).await?;
    refresh_provider_models(id.to_string());
    Some(models)
}

/// `GET /providers/{id}/models` — live model catalog for HTTP providers that
/// expose a discovery endpoint (currently `openrouter`). Always 200 with
/// `{ id, models: [{id,label,ctx?}] }`; an empty list means discovery failed
/// or the provider has no live catalog, and the renderer keeps its static
/// fallback. `?refresh=1` bypasses the TTL cache.
pub(super) async fn list_provider_models(
    Path(id): Path<String>,
    Query(q): Query<ModelsQuery>,
) -> Json<Value> {
    // Local installed models are discovered by the Ollama probe. The remote
    // catalog lists pull targets, which must never enter session model discovery.
    if id == "ollama" {
        return Json(provider_models_json(&id, &[]));
    }
    let refresh = q.refresh.unwrap_or(0) == 1;
    if !refresh {
        if let Some((at, models)) = provider_models_cache().read().await.get(&id).cloned() {
            if at.elapsed() < PROVIDER_MODELS_TTL {
                return Json(provider_models_json(&id, &models));
            }
        }
    }
    Json(provider_models_json(&id, &fetch_provider_models(&id).await))
}

/// Discover `id`'s models now and cache a non-empty result.
async fn fetch_provider_models(id: &str) -> ProviderModelList {
    let models = discover_provider_models(id).await;
    if !models.is_empty() {
        provider_models_cache()
            .write()
            .await
            .insert(id.to_string(), (Instant::now(), models.clone()));
    }
    models
}

/// The providers whose list is being refreshed behind an answer.
static PROVIDER_REFRESHES: OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    OnceLock::new();

/// Marks `id` as refreshing while it lives, so its task ending (or
/// panicking) clears the mark.
struct Refreshing(String);

impl Drop for Refreshing {
    fn drop(&mut self) {
        if let Some(refreshing) = PROVIDER_REFRESHES.get() {
            refreshing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&self.0);
        }
    }
}

/// Discover `id`'s models behind an answer already given, unless a refresh of
/// it is already running: one at a time per provider, as for the agents.
fn refresh_provider_models(id: String) {
    let started = PROVIDER_REFRESHES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id.clone());
    if !started {
        return;
    }
    let refreshing = Refreshing(id);
    tokio::spawn(async move {
        fetch_provider_models(&refreshing.0).await;
    });
}

/// The live list an earlier start kept for `id`, for the providers in
/// [`LIVE_LIST_PROVIDERS`].
async fn last_live_list(id: &str) -> Option<ProviderModelList> {
    let id = LIVE_LIST_PROVIDERS.iter().copied().find(|p| *p == id)?;
    tokio::task::spawn_blocking(move || read_live_cache::<ProviderModelList>(PROVIDER_LIST_DIR, id))
        .await
        .ok()
        .flatten()
        .filter(|models| !models.is_empty())
}

/// Keep `models`, the live list `id` just gave, for the next start.
async fn keep_live_list(id: &str, models: &ProviderModelList) {
    let Some(id) = LIVE_LIST_PROVIDERS.iter().copied().find(|p| *p == id) else {
        return;
    };
    let models = models.clone();
    let _ =
        tokio::task::spawn_blocking(move || write_live_cache(PROVIDER_LIST_DIR, id, &models)).await;
}

pub(super) async fn list_ollama_suggestions() -> Json<Value> {
    let models: ProviderModelList = fetch_remote_catalog("ollama")
        .await
        .into_iter()
        .filter(|model| model.active != Some(false))
        .collect();
    Json(provider_models_json("ollama", &models))
}

pub(super) fn provider_models_json(id: &str, models: &[ProviderModel]) -> Value {
    json!({
        "id": id,
        "models": models.iter().map(provider_model_json).collect::<Vec<_>>(),
    })
}

/// One model entry. Required `id`/`label`; every other field is omitted when
/// absent so live-discovery sources (which only know id/label/ctx) and the
/// richer remote catalog share one wire shape and the renderer reads whatever
/// is present (unknown-field tolerant on both sides).
fn provider_model_json(m: &ProviderModel) -> Value {
    let mut o = serde_json::Map::new();
    o.insert("id".into(), json!(m.id));
    o.insert("label".into(), json!(m.label));
    if let Some(ctx) = &m.ctx {
        o.insert("ctx".into(), json!(ctx));
    }
    if let Some(se) = m.supports_effort {
        o.insert("supports_effort".into(), json!(se));
    }
    if let Some(g) = &m.group {
        o.insert("group".into(), json!(g));
    }
    if let Some(n) = &m.note {
        o.insert("note".into(), json!(n));
    }
    if let Some(e) = &m.endpoint {
        o.insert("endpoint".into(), json!(e));
    }
    if let Some(e) = &m.effort {
        o.insert("effort".into(), e.clone());
    }
    o.insert("default".into(), json!(m.default));
    if let Some(a) = m.active {
        o.insert("active".into(), json!(a));
    }
    if let Some(p) = m.priority {
        o.insert("priority".into(), json!(p));
    }
    if let Some(tags) = &m.tags {
        o.insert("tags".into(), json!(tags));
    }
    if let Some(tool_call) = m.tool_call {
        o.insert("tool_call".into(), json!(tool_call));
    }
    if let Some(reasoning) = m.reasoning {
        o.insert("reasoning".into(), json!(reasoning));
    }
    if let Some(modalities) = &m.modalities {
        o.insert("modalities".into(), json!(modalities));
    }
    Value::Object(o)
}

async fn discover_provider_models(id: &str) -> ProviderModelList {
    // 1. Provider with a live `/models` endpoint we proxy directly.
    let live = match id {
        "openrouter" => discover_openrouter_models().await,
        "cloudflare-workers-ai" => discover_cloudflare_models().await,
        "grok" => discover_grok_models().await,
        "ollama-cloud" => discover_ollama_cloud_models().await,
        _ => Vec::new(),
    };
    if !live.is_empty() {
        keep_live_list(id, &live).await;
        return live;
    }
    // 2. Key-less remote catalog (fleetify.dev/api → jsDelivr origin). Covers
    //    every fixed-lineup HTTP provider (openai/anthropic/…) plus a degraded
    //    openrouter/cloudflare when their live call failed. Empty on miss → the
    //    renderer keeps the baked `default_models` fallback (chain layer 5).
    fetch_remote_catalog(id).await
}

/// The largest OpenRouter model list read: a few MB with every model's
/// description.
const OPENROUTER_MODELS_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Fetch OpenRouter's public `GET /api/v1/models`. No auth is required for the
/// catalog, but we attach the user's key when present so any account-specific
/// availability is reflected. Network / parse failures degrade to an empty
/// list, so the picker falls back to the curated catalog entries.
async fn discover_openrouter_models() -> ProviderModelList {
    let client = match fleetify_core::tls::http_client_builder()
        .timeout(Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut req = client.get("https://openrouter.ai/api/v1/models");
    // Same app-attribution headers we send on chat calls (OpenRouter
    // rankings), so every Fleetify→OpenRouter request is attributed the same.
    for (k, v) in crate::bridges::openai_compat::attribution_headers("openrouter") {
        req = req.header(*k, *v);
    }
    if let Some(key) = crate::providers::keys::get_key("openrouter") {
        req = req.bearer_auth(key);
    }
    let body: Value = match req.send().await {
        Ok(r) if r.status().is_success() => {
            match read_json_capped(r, OPENROUTER_MODELS_MAX_BYTES).await {
                Some(v) => v,
                None => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    parse_openrouter_models(&body)
}

/// Pure parser for the OpenRouter `/models` payload — testable without HTTP.
/// Maps `data: [{ id, name, context_length }]` to the picker shape, sorted by
/// id for a stable rail order.
pub(super) fn parse_openrouter_models(body: &Value) -> ProviderModelList {
    let Some(arr) = body.get("data").and_then(|d| d.as_array()) else {
        return Vec::new();
    };
    let mut out: ProviderModelList = arr
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|x| x.as_str())?.to_string();
            let label = m
                .get("name")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| id.clone());
            let ctx = m
                .get("context_length")
                .and_then(|x| x.as_u64())
                .map(humanize_context);
            Some(ProviderModel::basic(id, label, ctx))
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Fetch xAI's `GET {base}/models` (OpenAI-shaped: `data: [{ id, context_length }]`).
/// Unlike OpenRouter, the xAI catalog is account-scoped and REQUIRES the key, so a
/// missing key → empty list and the renderer falls back to the remote catalog /
/// baked `GROK_MODELS`. Network / parse failures also degrade to empty.
async fn discover_grok_models() -> ProviderModelList {
    let Some(key) = crate::providers::keys::get_key("grok") else {
        return Vec::new();
    };
    let base = crate::providers::find_provider("grok")
        .map(|s| s.default_base_url)
        .unwrap_or("https://api.x.ai/v1");
    let client = match fleetify_core::tls::http_client_builder()
        .timeout(Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let url = format!("{base}/models");
    let body: Value = match client.get(&url).bearer_auth(&key).send().await {
        Ok(r) if r.status().is_success() => match r.json().await {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    parse_grok_models(&body)
}

/// Map xAI's OpenAI-compatible `GET /v1/models` payload (`data: [{id, context_length}]`)
/// into our `ProviderModel`s, sorted by id. Pure — unit-tested without a network call.
pub(super) fn parse_grok_models(body: &Value) -> ProviderModelList {
    let Some(arr) = body.get("data").and_then(|d| d.as_array()) else {
        return Vec::new();
    };
    let mut out: ProviderModelList = arr
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|x| x.as_str())?.to_string();
            let ctx = m
                .get("context_length")
                .and_then(|x| x.as_u64())
                .map(humanize_context);
            let label = id.clone();
            Some(ProviderModel::basic(id, label, ctx))
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Fetch Ollama Cloud's model list (`GET {base}/api/tags`). The list is open
/// (no key required), but we attach the stored key when present so a future
/// auth-gated list still works. Network / parse failures degrade to an empty
/// list, so the picker falls back to the curated catalog entries.
async fn discover_ollama_cloud_models() -> ProviderModelList {
    // Resolve the cloud base the same way dispatch does
    // (`chat::ollama_cloud_base_url_from_cfg`) so a configured
    // `providers.ollama_cloud_base_url` override is honored here too. With no
    // override this still yields `https://ollama.com` (the catalog default), so
    // it's a no-op for users who never set one.
    let base = crate::engine::ollama_cloud_base_url_from_cfg();
    let client = match fleetify_core::tls::http_client_builder()
        .timeout(Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let url = format!("{}/api/tags", base.trim_end_matches('/'));
    let mut req = client.get(&url);
    if let Some(key) = crate::providers::keys::get_key("ollama-cloud") {
        req = req.bearer_auth(key);
    }
    let body: Value = match req.send().await {
        Ok(r) if r.status().is_success() => match r.json().await {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    parse_ollama_tags_models(&body)
}

/// Pure parser for Ollama's `GET /api/tags` payload — testable without HTTP.
/// Maps `models: [{ name, ... }]` to the picker shape (each entry's `name` is
/// both id and label), sorted by id for a stable rail order. Unlike OpenAI's
/// `/v1/models`, Ollama returns `models`, not `data`.
pub(super) fn parse_ollama_tags_models(body: &Value) -> ProviderModelList {
    let Some(arr) = body.get("models").and_then(|m| m.as_array()) else {
        return Vec::new();
    };
    let mut out: ProviderModelList = arr
        .iter()
        .filter_map(|m| {
            let name = m.get("name").and_then(|n| n.as_str())?.to_string();
            Some(ProviderModel::basic(name.clone(), name, None))
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Fetch Cloudflare Workers AI's live model catalog via
/// `GET /accounts/{id}/ai/models/search`, keeping only Text Generation (chat)
/// models. Requires the stored account id + token; either missing (or any
/// network/parse failure) degrades to an empty list so the picker falls back
/// to the curated catalog. Mirrors `discover_openrouter_models`, but
/// Cloudflare's catalog is account-scoped so it needs auth (OpenRouter's is
/// public).
async fn discover_cloudflare_models() -> ProviderModelList {
    let Some(account_id) = crate::providers::keys::get_cloudflare_account_id() else {
        return Vec::new();
    };
    let Some(token) = crate::providers::keys::get_key("cloudflare-workers-ai") else {
        return Vec::new();
    };
    let client = match fleetify_core::tls::http_client_builder()
        .timeout(Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    // The catalog is small (<100 models). Page through 100 at a time and stop
    // at the first short page; cap pages defensively so a malformed
    // result_info can't loop us.
    let mut out: ProviderModelList = Vec::new();
    for page in 1..=4u32 {
        let url = format!(
            "https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/models/search?per_page=100&page={page}"
        );
        let body: Value = match client.get(&url).bearer_auth(&token).send().await {
            Ok(r) if r.status().is_success() => match r.json().await {
                Ok(v) => v,
                Err(_) => break,
            },
            _ => break,
        };
        let raw_len = body
            .get("result")
            .and_then(|d| d.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        out.extend(parse_cloudflare_models(&body));
        if raw_len < 100 {
            break; // last page
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

/// Pure parser for the Cloudflare `/ai/models/search` payload — testable
/// without HTTP. Keeps only `task.name == "Text Generation"` entries, mapping
/// `result[].name` (the `@cf/...` id) to the picker shape. Label is the id's
/// last path segment for a compact rail entry.
pub(super) fn parse_cloudflare_models(body: &Value) -> ProviderModelList {
    let Some(arr) = body.get("result").and_then(|d| d.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter(|m| {
            m.get("task")
                .and_then(|t| t.get("name"))
                .and_then(|n| n.as_str())
                == Some("Text Generation")
        })
        .filter_map(|m| {
            let id = m.get("name").and_then(|x| x.as_str())?.to_string();
            let label = id.rsplit('/').next().unwrap_or(&id).to_string();
            Some(ProviderModel::basic(id, label, None))
        })
        .collect()
}
