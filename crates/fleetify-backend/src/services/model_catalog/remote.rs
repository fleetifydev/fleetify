//! Fetching a provider's catalog, with the in-memory and on-disk caches.

use super::*;

// ── Remote model catalog (fleetify.dev/api → jsDelivr) ──────────────────────
// The key-less baseline layer of the model-resolution chain (see
// docs/MODEL_DISCOVERY.md). Both the per-provider HTTP endpoint and the
// per-agent endpoint fall through to this when their live source is empty, so
// binary-embedded providers/agents (openai/anthropic/claude/codex/…) source
// their lineup from the published catalog instead of the baked `CATALOG`.

pub(super) const REMOTE_CATALOG_TTL: Duration = Duration::from_secs(600);

/// Negative-cache window: a miss (API + CDN both unreachable / empty) is cached
/// briefly so a picker open doesn't re-fan the slow fetch every time, while
/// still recovering quickly once the catalog comes online.
const REMOTE_CATALOG_MISS_TTL: Duration = Duration::from_secs(60);

static REMOTE_CATALOG_CACHE: OnceLock<RwLock<HashMap<String, (Instant, ProviderModelList)>>> =
    OnceLock::new();

pub(crate) fn remote_catalog_cache(
) -> &'static RwLock<HashMap<String, (Instant, ProviderModelList)>> {
    REMOTE_CATALOG_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// On-disk persistence of the last successful remote-catalog fetch, under
/// FLEETIFY_HOME so it survives restarts and is shared across windows. This is
/// the offline / cold-start fallback that lets us drop the build-time embedded
/// model lists (see docs/superpowers/specs/2026-06-15-runtime-model-catalog.md).
pub(super) fn disk_cache_path(id: &str) -> PathBuf {
    fleetify_core::fleetify_home()
        .join("models-cache")
        .join(format!("{id}.json"))
}

/// Last-persisted catalog for `id`, or `None` if absent / empty / corrupt.
pub(super) fn read_disk_cache(id: &str) -> Option<ProviderModelList> {
    let body = std::fs::read_to_string(disk_cache_path(id)).ok()?;
    let models: ProviderModelList = serde_json::from_str(&body).ok()?;
    if models.is_empty() {
        None
    } else {
        Some(models)
    }
}

/// Persist a non-empty fetched catalog (atomic tmp+rename). Best-effort and
/// never persists an empty list, so a transient offline fetch can't clobber the
/// last-good lineup.
pub(super) fn write_disk_cache(id: &str, models: &ProviderModelList) {
    if models.is_empty() {
        return;
    }
    let path = disk_cache_path(id);
    let Some(dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_string(models) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Persist a fresh non-empty fetch, or restore the last-persisted catalog when
/// the fetch came back empty (offline / both remote sources unreachable).
pub(super) fn persist_or_restore(id: &str, fetched: ProviderModelList) -> ProviderModelList {
    if !fetched.is_empty() {
        write_disk_cache(id, &fetched);
        fetched
    } else {
        read_disk_cache(id).unwrap_or(fetched)
    }
}

// ── Last-known lists of the live sources ────────────────────────────────────
// What an agent's live probe, or a provider's live `/models` call, found the
// last time it answered. Kept on disk so a later start can show the list at
// once while it asks again behind it, and so a probe that fails keeps the
// list it found before instead of dropping to a placeholder.

/// Where the last list of `id`'s live source is kept:
/// `models-cache/<kind>/<id>.json`, apart from the remote catalog's
/// `models-cache/<id>.json`. Callers pass only catalog ids (static strings),
/// never a segment taken from a request.
pub(crate) fn live_cache_path(kind: &str, id: &str) -> PathBuf {
    fleetify_core::fleetify_home()
        .join("models-cache")
        .join(kind)
        .join(format!("{id}.json"))
}

/// The record [`write_live_cache`] last kept for `id`, or `None` when there is
/// none or it doesn't parse (a format from another version).
pub(crate) fn read_live_cache<T: serde::de::DeserializeOwned>(kind: &str, id: &str) -> Option<T> {
    let body = std::fs::read_to_string(live_cache_path(kind, id)).ok()?;
    serde_json::from_str(&body).ok()
}

/// Keep `value` as `id`'s last-known record (atomic tmp+rename). Best-effort:
/// a failed write only means the next start probes before it can show a list.
/// Each call writes its own temp file: two refreshes of one provider can
/// write at once, and with a shared one the second could truncate it after
/// the first renamed it into place.
pub(crate) fn write_live_cache<T: Serialize>(kind: &str, id: &str, value: &T) {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = live_cache_path(kind, id);
    let Some(dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_string(value) else {
        return;
    };
    let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{write}.tmp", std::process::id()));
    if std::fs::write(&tmp, json).is_ok() {
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The lineup the embedded snapshot (`assets/models-snapshot.json`) lists for
/// `id`, without the models it hides: the layer under the remote catalog and
/// its disk copy, for a first start with no network. Empty when the snapshot
/// has no entry for `id`.
pub(crate) fn snapshot_catalog(id: &str) -> ProviderModelList {
    let Some(entry) = crate::providers::catalog_snapshot::snapshot_providers()
        .and_then(|providers| providers.get(id))
    else {
        return Vec::new();
    };
    let mut entry = entry.clone();
    if let Some(models) = entry.get_mut("models").and_then(|m| m.as_array_mut()) {
        models.retain(|m| m.get("hidden").and_then(|h| h.as_bool()) != Some(true));
    }
    parse_remote_catalog(&entry)
}

/// `id`'s curated lineup: the remote catalog (or the copy of it kept on disk),
/// else the embedded snapshot. Empty only when neither lists `id`.
pub(crate) async fn catalog_or_snapshot(id: &str) -> ProviderModelList {
    let remote = fetch_remote_catalog(id).await;
    if !remote.is_empty() {
        return remote;
    }
    snapshot_catalog(id)
}

/// Base URL of the Fleetify model-catalog serving API. Overridable so dev/CI
/// can point at a local mock or staging; defaults to prod.
pub(super) fn models_api_base() -> String {
    std::env::var("FLEETIFY_MODELS_API")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://fleetify.dev/api".to_string())
}

/// jsDelivr ref (tag/branch) for the direct-CDN fallback. Pin a release tag in
/// prod; defaults to `main`.
pub(super) fn models_cdn_tag() -> String {
    std::env::var("FLEETIFY_MODELS_TAG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "main".to_string())
}

/// The largest per-provider catalog read. The whole embedded snapshot, every
/// provider at once, is under 300 KB.
const CATALOG_MAX_BYTES: usize = 4 * 1024 * 1024;

/// Fetch a provider/agent's curated models from the remote catalog, TTL-cached.
/// Tries the serving API first, then the jsDelivr origin directly; any failure
/// degrades to an empty list (cached briefly) so callers fall to the baked
/// catalog. Never blocks long — short per-request timeout.
pub(crate) async fn fetch_remote_catalog(id: &str) -> ProviderModelList {
    if let Some((at, models)) = remote_catalog_cache().read().await.get(id).cloned() {
        let ttl = if models.is_empty() {
            REMOTE_CATALOG_MISS_TTL
        } else {
            REMOTE_CATALOG_TTL
        };
        if at.elapsed() < ttl {
            return models;
        }
    }
    // Fetch fresh; persist a good result to disk, or restore the last-persisted
    // lineup when the fetch came back empty (offline / both sources unreachable).
    let models = persist_or_restore(id, fetch_remote_catalog_uncached(id).await);
    // Cache even an empty result (negative cache) to bound the fetch fan-out.
    remote_catalog_cache()
        .write()
        .await
        .insert(id.to_string(), (Instant::now(), models.clone()));
    models
}

async fn fetch_remote_catalog_uncached(id: &str) -> ProviderModelList {
    let client = match fleetify_core::tls::http_client_builder()
        .timeout(Duration::from_secs(3))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let version = active_catalog_version().await;
    // 1. Serving API: `…/providers/{id}/models` — SKIPPED while we're inside a
    //    staged rollout. The API serves one catalog; if we've been assigned a
    //    different one it simply can't hand us that payload, and asking anyway
    //    would silently drop us back onto the stable lineup. This is the whole
    //    reason the rollout lives in the pointer: the payload is an immutable,
    //    CDN-addressable artifact, so a slice can be served without the API
    //    having to hold two catalogs at once.
    if !version.is_staged() {
        let api_url = format!(
            "{}/providers/{}/models",
            models_api_base().trim_end_matches('/'),
            id
        );
        if let Some(models) = try_fetch_catalog(&client, id, &api_url).await {
            return models;
        }
    }
    // 2. jsDelivr origin: the catalog's built per-provider file, at the tag we
    //    were assigned (falling back to the configured ref when the pointer
    //    hasn't answered yet). Also the path that let the app consume the
    //    catalog before the serving API existed.
    let cdn_url = format!(
        "https://cdn.jsdelivr.net/gh/fleetifydev/models@{}/dist/providers/{}.json",
        version.tag.as_deref().unwrap_or(&models_cdn_tag()),
        id
    );
    try_fetch_catalog(&client, id, &cdn_url)
        .await
        .unwrap_or_default()
}

/// GET one catalog URL and parse it. `None` on any network/parse failure OR an
/// empty model list, so the caller can try the next source in the chain.
async fn try_fetch_catalog(
    client: &reqwest::Client,
    provider_id: &str,
    url: &str,
) -> Option<ProviderModelList> {
    let body: Value = match client.get(url).send().await {
        Ok(r) if r.status().is_success() => read_json_capped(r, CATALOG_MAX_BYTES).await?,
        _ => return None,
    };
    let models = parse_remote_catalog(&body);
    if models.is_empty() {
        None
    } else {
        // The same payload carries each model's price; costs follow it.
        crate::services::pricing::record_catalog(provider_id, &body);
        Some(models)
    }
}

/// Pure parser for the catalog payload — testable without HTTP. Accepts both
/// the serving-API shape (`{ models: [...] }`) and the jsDelivr per-provider
/// file (`{ provider: { models: [...] } }`). Maps each entry's numeric
/// `context` to a humanized ctx string and carries the picker metadata.
pub(crate) fn parse_remote_catalog(body: &Value) -> ProviderModelList {
    let Some(arr) = body
        .get("models")
        .or_else(|| body.get("provider").and_then(|p| p.get("models")))
        .and_then(|m| m.as_array())
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|x| x.as_str())?.to_string();
            let label = m
                .get("label")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| id.clone());
            let str_field = |k: &str| {
                m.get(k)
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            Some(ProviderModel {
                id,
                label,
                ctx: m
                    .get("context")
                    .and_then(|x| x.as_u64())
                    .map(humanize_context),
                supports_effort: m.get("supports_effort").and_then(|x| x.as_bool()),
                group: str_field("group"),
                note: str_field("note"),
                endpoint: str_field("endpoint"),
                effort: m.get("effort").cloned().filter(|v| !v.is_null()),
                default: m.get("default").and_then(|x| x.as_bool()).unwrap_or(false),
                active: m.get("active").and_then(|x| x.as_bool()),
                priority: m.get("priority").and_then(|x| x.as_i64()),
                tags: m
                    .get("tags")
                    .and_then(|x| serde_json::from_value(x.clone()).ok()),
                tool_call: m.get("tool_call").and_then(|x| x.as_bool()),
                reasoning: m.get("reasoning").and_then(|x| x.as_bool()),
                modalities: m
                    .get("modalities")
                    .and_then(|x| serde_json::from_value(x.clone()).ok()),
            })
        })
        .collect()
}
