//! The provider catalog with capabilities, the HTTP health snapshot, install
//! hints and the catalog staleness check.

use super::*;

/// POST /providers/catalog/revalidate — the renderer's staleness check, fired
/// on natural triggers (window focus, model-picker open). Cheap: one small
/// conditional-ish GET of the catalog pointer, debounced server-side. POST
/// because it mutates cache state.
///
/// `changed: true` means the lineup the renderer holds is stale and it should
/// re-discover; `probed: false` means the debounce collapsed this call.
pub(super) async fn revalidate_catalog() -> Json<Value> {
    let r = revalidate_remote_catalog(false).await;
    Json(json!({
        "ok": true,
        "changed": r.changed,
        "probed": r.probed,
        "commit": r.version.commit,
        "tag": r.version.tag,
    }))
}

/// CATALOG serialized to JSON with each provider's capability descriptors
/// (permission / tool_matrix / timing) merged in. Per-model effort is
/// delivered with the model lists (catalog model entries + the dynamic
/// `available_models_update` event), not here.
pub fn catalog_with_capabilities() -> Vec<serde_json::Value> {
    crate::providers::CATALOG
        .iter()
        .map(|p| {
            let mut v = serde_json::to_value(p).unwrap_or(serde_json::Value::Null);
            if let Some(obj) = v.as_object_mut() {
                obj.insert(
                    "permission".into(),
                    serde_json::to_value(capabilities::permission_capability(p.id)).unwrap(),
                );
                obj.insert(
                    "tool_matrix".into(),
                    serde_json::to_value(capabilities::tool_matrix(p.id)).unwrap(),
                );
                obj.insert(
                    "timing".into(),
                    serde_json::to_value(capabilities::config_timing(p.id)).unwrap(),
                );
            }
            v
        })
        .collect()
}

/// Static catalog that drives Settings → Models tiles, Settings → Agents
/// tiles, and the chat composer's grouped model picker. Returns the
/// provider registry enriched with capability descriptors — no I/O, no
/// auth check, safe to poll without rate-limiting concerns.
pub(super) async fn providers_catalog() -> Json<Vec<serde_json::Value>> {
    Json(catalog_with_capabilities())
}

/// Read the prewarmed HTTP-provider health cache. Always returns a
/// 200 + a snapshot map; missing entries mean "warm hasn't completed
/// yet". The renderer treats absent ids as a brief Testing… state.
pub(super) async fn http_health(State(st): State<AppState>) -> Json<Value> {
    let snapshot = st.http_health_cache.get().await.unwrap_or_default();
    Json(json!({ "ok": true, "providers": snapshot }))
}

/// Resolve the per-OS install hint for a provider. Returns the override
/// matching `cfg!()` when `install_hints` is set, otherwise falls back
/// to the static `install_hint`.
pub fn resolve_install_hint(spec: &crate::providers::ProviderSpec) -> &'static str {
    spec.install_hints
        .as_ref()
        .map(|h| {
            if cfg!(windows) {
                h.windows
            } else if cfg!(target_os = "macos") {
                h.macos
            } else {
                h.linux
            }
        })
        .unwrap_or(spec.install_hint)
}
