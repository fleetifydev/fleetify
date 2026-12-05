//! What is cached about a container: agent probes, facts like its user,
//! and the last failed agent install.

use super::*;

/// How long a probe answer stays good. The picker's answer goes stale the
/// moment a container is stopped or replaced, but re-asking on every single
/// turn cost a `docker exec` round trip with an 8-second timeout on the hot
/// path of every message.
const PROBE_TTL: Duration = Duration::from_secs(60);

type Cache<V> = std::sync::Mutex<HashMap<String, (V, Instant)>>;

fn probe_cache() -> &'static Cache<bool> {
    static C: OnceLock<Cache<bool>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn facts_cache() -> &'static Cache<String> {
    static C: OnceLock<Cache<String>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Why the last auto-install into a container failed, per (container, agent).
///
/// The failure detail streams into the session as a transient setup step —
/// visible for a second, then gone — while the error that PERSISTS is the
/// spawn pre-flight's generic "not installed". So the one message that
/// explains the situation ("this image has no npm…") evaporated and the one
/// that stays taught nothing. The pre-flight reads this memory to say both.
/// No TTL: the reason stays true until an install succeeds, which clears it.
pub(super) fn install_failures() -> &'static std::sync::Mutex<HashMap<String, String>> {
    static C: OnceLock<std::sync::Mutex<HashMap<String, String>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The remembered reason the agent could not be auto-installed here, if any.
pub fn last_install_failure(container_id: &str, provider_id: &str) -> Option<String> {
    let binary = super::super::providers::spec_for(provider_id)?.binary;
    install_failures()
        .lock()
        .ok()?
        .get(&key(container_id, binary))
        .cloned()
}

fn cache_get<V: Clone>(cache: &Cache<V>, key: &str) -> Option<V> {
    let guard = cache.lock().ok()?;
    let (v, at) = guard.get(key)?;
    (at.elapsed() < PROBE_TTL).then(|| v.clone())
}

fn cache_put<V>(cache: &Cache<V>, key: &str, value: V) {
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key.to_string(), (value, Instant::now()));
    }
}

/// Drop every cached answer about `container_id`.
///
/// Called when an exec fails in a way that means the container is gone —
/// otherwise a stopped-and-recreated container keeps answering from a cache
/// that describes the old one for up to a minute.
pub fn invalidate(container_id: &str) {
    let prefix = format!("{container_id}\u{1}");
    for_each_cache(|keys| keys.retain(|k, _| !k.starts_with(&prefix)));
}

fn for_each_cache(mut f: impl FnMut(&mut HashMap<String, (String, Instant)>)) {
    if let Ok(mut g) = facts_cache().lock() {
        f(&mut g);
    }
    if let Ok(mut g) = probe_cache().lock() {
        // Same key shape, different value type — retain by key only.
        g.retain(|k, _| !k.starts_with(&format!("{}\u{1}", k.split('\u{1}').next().unwrap_or(""))));
    }
}

pub(super) fn key(container_id: &str, what: &str) -> String {
    format!("{container_id}\u{1}{what}")
}

/// Is `agent` installed inside `container_id`? Cached for [`PROBE_TTL`] per
/// (container, agent) pair — a different agent in the same container is a
/// different question.
pub async fn probe_agent_cached(container_id: &str, agent: &str) -> bool {
    let k = key(container_id, agent);
    if let Some(v) = cache_get(probe_cache(), &k) {
        return v;
    }
    let present = crate::services::execution::container::docker_cli::probe_agent_in_container(
        container_id,
        agent,
    )
    .await;
    cache_put(probe_cache(), &k, present);
    present
}

/// Read one fact out of the container via `sh -c`, cached.
async fn container_fact(container_id: &str, what: &str, script: &str, fallback: &str) -> String {
    let k = key(container_id, what);
    if let Some(v) = cache_get(facts_cache(), &k) {
        return v;
    }
    if !container_id_re().is_match(container_id) {
        return fallback.to_string();
    }
    let (rc, out, _) = run_docker(&["exec", container_id, "sh", "-c", script], 8).await;
    let value = match (rc, out.trim()) {
        (0, v) if !v.is_empty() => v.to_string(),
        _ => {
            tracing::warn!(
                target: "fleetify::container",
                container = container_id,
                what,
                "container probe gave nothing; assuming '{fallback}'"
            );
            fallback.to_string()
        }
    };
    cache_put(facts_cache(), &k, value.clone());
    value
}

/// The user the container runs as.
///
/// claude-code refuses `--dangerously-skip-permissions` when it is root, so
/// the flag can only be added once this is known — and a plain `docker run`
/// container IS root, which is why the flag cannot be static.
pub async fn container_user(container_id: &str) -> String {
    container_fact(container_id, "user", "id -un", "root").await
}

/// Is the container running right now? Uncached — this is the liveness
/// question the UI's dead-container indicator asks, and a stale "yes" is the
/// one answer that helps nobody.
pub async fn is_alive(container_id: &str) -> bool {
    if !container_id_re().is_match(container_id) {
        return false;
    }
    let (rc, out, _) = run_docker(&["inspect", "-f", "{{.State.Running}}", container_id], 6).await;
    rc == 0 && out.trim() == "true"
}
