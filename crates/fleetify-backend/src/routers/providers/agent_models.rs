//! Models of CLI agents: live discovery, its cache (kept on disk for the
//! live-probe agents, so a start can show the lists an earlier one found)
//! and the startup warm-up.

use std::sync::Arc;

use serde::Serialize;

use super::*;
use crate::services::model_catalog::{catalog_or_snapshot, read_live_cache, write_live_cache};

type ModelList = Vec<(String, String)>; // (id, label)

/// What is known about one agent's models.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct KnownModels {
    /// What its last successful probe found; empty until one has.
    #[serde(default)]
    models: ModelList,
    /// The agent's configured/active model id (Hermes only today) — surfaced
    /// so the renderer can resolve & self-heal the `"default"` placeholder;
    /// `None` for agents that don't report one. Kept with the list, but
    /// answered only once confirmed ([`CachedModels::confirmed_current`]).
    #[serde(default)]
    current: Option<String>,
    /// Whether its latest probe found nothing (not installed, signed out,
    /// failed or timed out). `models` are then the ones found before.
    #[serde(default)]
    last_probe_failed: bool,
}

/// One agent's cache entry.
#[derive(Clone)]
struct CachedModels {
    /// When a probe of it last finished in this run; `None` for a record an
    /// earlier run kept on disk.
    checked_at: Option<Instant>,
    known: KnownModels,
}

impl CachedModels {
    /// Whether it answers without a probe: a successful probe within the TTL.
    /// A failed one never does, so the next request probes again (onboarding's
    /// sign-in check counts on that).
    fn fresh(&self) -> bool {
        !self.known.last_probe_failed
            && self
                .checked_at
                .is_some_and(|at| at.elapsed() < AGENT_MODELS_TTL)
    }

    /// The agent's configured model, only when a successful probe in this run
    /// reported it. After a failed probe, or from an earlier run's record on
    /// disk, `current` may be a model the user has since changed away from,
    /// and the renderer saves it into a session (the Hermes `"default"`
    /// heal), so it isn't reported then.
    fn confirmed_current(&self) -> Option<String> {
        if self.checked_at.is_some() && !self.known.last_probe_failed {
            self.known.current.clone()
        } else {
            None
        }
    }
}

const AGENT_MODELS_TTL: Duration = Duration::from_secs(120);

/// The folder under `models-cache/` the agents' last-known lists are kept in.
const AGENT_LIST_DIR: &str = "agents";

static AGENT_MODELS_CACHE: OnceLock<RwLock<HashMap<String, CachedModels>>> = OnceLock::new();

fn agent_models_cache() -> &'static RwLock<HashMap<String, CachedModels>> {
    AGENT_MODELS_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// One lock per live-probe agent, held for the length of a probe of it.
type ProbeLocks = HashMap<&'static str, Arc<tokio::sync::Mutex<()>>>;

static AGENT_PROBE_LOCKS: OnceLock<std::sync::Mutex<ProbeLocks>> = OnceLock::new();

fn probe_lock(id: &'static str) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = AGENT_PROBE_LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks.entry(id).or_default().clone()
}

/// `GET /agents/{id}/models` — discovered model catalog for a live-model CLI
/// agent (`opencode`, `grok-build`, `github-copilot`, `hermes`, the ACP agents).
/// Always 200 with `{ id, models: [{id,label}] }`. A probe that finds nothing
/// keeps the list found before; with none, the answer is the remote catalog's
/// lineup, else (live-probe agents) the embedded snapshot's, else empty (the
/// renderer then keeps its static fallback). `?refresh=1` probes even when the TTL cache could
/// answer. `?cached=1` (the renderer's startup preload) answers at once with
/// any list known, an earlier start's included, and probes behind it; it
/// waits only for an agent with nothing known yet.
pub(super) async fn list_agent_models(
    Path(id): Path<String>,
    Query(q): Query<ModelsQuery>,
    Query(cached): Query<CachedQuery>,
) -> Json<Value> {
    let cwd = q.cwd.unwrap_or_default();
    let refresh = q.refresh.unwrap_or(0) == 1;
    let cached = cached.on();

    if let Some(entry) = agent_models(&id, &cwd, refresh, cached).await {
        if !entry.known.models.is_empty() {
            return Json(models_json(
                &id,
                &entry.known.models,
                &entry.confirmed_current(),
            ));
        }
    }
    // No list from a probe, now or before — the agent isn't installed or
    // signed in, or it's a baked-lineup agent with no probe
    // (claude/codex/kimi). Fall back to the remote catalog so the picker
    // sources the real lineup instead of the renderer's last-ditch
    // CLI_MODELS. Rich shape (ctx + effort). A live-probe agent, whose
    // CLI_MODELS entry is at best a placeholder, also falls back to the
    // embedded snapshot; a baked-lineup agent keeps its offline CLI_MODELS.
    let lineup = if live_probe_id(&id).is_some() {
        catalog_or_snapshot(&id).await
    } else {
        fetch_remote_catalog(&id).await
    };
    Json(provider_models_json(&id, &lineup))
}

/// The cache entry to answer for `id` with, probing first when nothing known
/// can answer (see [`list_agent_models`]). `None` for an agent without a
/// live probe.
async fn agent_models(id: &str, cwd: &str, refresh: bool, cached: bool) -> Option<CachedModels> {
    let id = live_probe_id(id)?;
    if !refresh {
        if let Some(entry) = known_entry(id).await {
            if entry.fresh() {
                return Some(entry);
            }
            if cached {
                refresh_in_background(id, cwd);
                return Some(entry);
            }
        }
    }
    Some(probe_agent(id, cwd, refresh).await)
}

/// `id` as its entry in [`LIVE_PROBE_AGENTS`]: the agents with a probe in
/// [`discover_agent_models`]. Only these are probed, cached and kept on disk,
/// so a cache key or file name never comes from a request.
fn live_probe_id(id: &str) -> Option<&'static str> {
    LIVE_PROBE_AGENTS.iter().copied().find(|agent| *agent == id)
}

/// Whether `id`'s binary is there, found the way its bridge finds it.
fn agent_installed(id: &str) -> bool {
    crate::providers::find_agent(id)
        .is_some_and(|spec| cli_auth::resolve_bin(id, spec.bin).is_some())
}

/// What is known about `id`: this run's cache entry, else the record an
/// earlier run kept on disk, which then joins the cache.
async fn known_entry(id: &'static str) -> Option<CachedModels> {
    if let Some(entry) = agent_models_cache().read().await.get(id) {
        return Some(entry.clone());
    }
    let known: KnownModels =
        tokio::task::spawn_blocking(move || read_live_cache(AGENT_LIST_DIR, id))
            .await
            .ok()
            .flatten()?;
    let entry = CachedModels {
        checked_at: None,
        known,
    };
    Some(
        agent_models_cache()
            .write()
            .await
            .entry(id.to_string())
            .or_insert(entry)
            .clone(),
    )
}

/// Probe `id` now, or join the probe of it already running: two at once would
/// spawn the agent twice, and two `agy acp` probes would each save, then
/// delete, a conversation. The probe runs in its own task, holding the
/// agent's lock, so a request that goes away mid-probe can't cut it off
/// before it cleans up after itself, and what it finds is still kept. A
/// `refresh` waits for a running probe, then probes again, so its answer
/// comes from a probe that started after it asked.
async fn probe_agent(id: &'static str, cwd: &str, refresh: bool) -> CachedModels {
    let lock = probe_lock(id);
    let probing = match lock.clone().try_lock_owned() {
        Ok(free) => free,
        Err(_) => {
            // A probe of it is running: what it finds answers this caller
            // too, once it has kept it. Probe only if it kept nothing. A
            // refresh probes again all the same: the running probe may have
            // started before a key or sign-in the caller wants tested.
            let done = lock.lock_owned().await;
            if !refresh {
                if let Some(entry) = agent_models_cache().read().await.get(id) {
                    if entry.checked_at.is_some() {
                        return entry.clone();
                    }
                }
            }
            done
        }
    };
    let cwd = cwd.to_string();
    let probe = tokio::spawn(async move {
        let _probing = probing;
        let started = Instant::now();
        let (models, current) = discover_agent_models(id, &cwd).await;
        record_probe(id, models, current, started.elapsed()).await
    });
    match probe.await {
        Ok(entry) => entry,
        Err(e) => {
            tracing::warn!(target: "agent_models", agent = id, "the model probe stopped: {e}");
            known_entry(id).await.unwrap_or(CachedModels {
                checked_at: None,
                known: KnownModels {
                    last_probe_failed: true,
                    ..KnownModels::default()
                },
            })
        }
    }
}

/// Probe `id` behind an answer already given (see [`probe_agent`]: a probe
/// already running is joined, not repeated).
fn refresh_in_background(id: &'static str, cwd: &str) {
    let cwd = cwd.to_string();
    tokio::spawn(async move {
        probe_agent(id, &cwd, false).await;
    });
}

/// Keep what a probe of `id` found; when it found nothing, keep the list found
/// before, marked as such. The record goes to disk when it changed, unless it
/// would only say that an agent that isn't installed has no models.
async fn record_probe(
    id: &'static str,
    models: ModelList,
    current: Option<String>,
    took: Duration,
) -> CachedModels {
    let before = known_entry(id).await.map(|entry| entry.known);
    let known = if models.is_empty() {
        tracing::debug!(
            target: "agent_models",
            agent = id,
            took_ms = took.as_millis() as u64,
            kept = before.as_ref().map_or(0, |k| k.models.len()),
            "the model probe found no models; keeping the last known list"
        );
        KnownModels {
            last_probe_failed: true,
            ..before.clone().unwrap_or_default()
        }
    } else {
        tracing::debug!(
            target: "agent_models",
            agent = id,
            took_ms = took.as_millis() as u64,
            models = models.len(),
            "the model probe found models"
        );
        KnownModels {
            models,
            current,
            last_probe_failed: false,
        }
    };
    let entry = CachedModels {
        checked_at: Some(Instant::now()),
        known,
    };
    agent_models_cache()
        .write()
        .await
        .insert(id.to_string(), entry.clone());
    let changed = before.as_ref() != Some(&entry.known);
    if changed && (!entry.known.models.is_empty() || agent_installed(id)) {
        let known = entry.known.clone();
        let _ =
            tokio::task::spawn_blocking(move || write_live_cache(AGENT_LIST_DIR, id, &known)).await;
    }
    entry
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
    note_probe_verdict_against(id, None, res)
}

/// [`note_probe_verdict`], for a probe whose child was given Fleetify keys
/// with the fingerprint `keys`: its verdict counts only if those are still
/// the current keys. A key the shell pushes while the probe runs (the boot
/// probes start before it pushes the keychain keys) leaves the verdict
/// unrecorded, whichever way it went.
fn note_probe_verdict_against<T>(
    id: &str,
    keys: Option<u64>,
    res: anyhow::Result<T>,
) -> anyhow::Result<T> {
    match &res {
        Ok(_) => match keys {
            Some(keys) => cli_auth::note_signed_in_with(id, keys),
            None => cli_auth::note_signed_in(id),
        },
        Err(e) if crate::bridges::acp::is_sign_in_error(&format!("{e:#}")) => match keys {
            Some(keys) => cli_auth::note_sign_in_rejected_with(id, keys),
            None => cli_auth::note_sign_in_rejected(id),
        },
        Err(_) => {}
    }
    res
}

/// A probe's models, or none when it failed. The error is logged (at debug
/// for an agent that isn't installed, which is no fault); the caller keeps
/// the last known list, or falls back to the catalog.
fn probe_models<T>(id: &str, res: anyhow::Result<Vec<T>>) -> Vec<T> {
    res.unwrap_or_else(|e| {
        if agent_installed(id) {
            tracing::info!(target: "agent_models", agent = id, "the model probe failed: {e:#}");
        } else {
            tracing::debug!(target: "agent_models", agent = id, "no model probe, not installed: {e:#}");
        }
        Vec::new()
    })
}

/// Returns `(models, current)`. `current` is the agent's configured/active model
/// id and is only populated for Hermes (from its inventory) — see
/// [`crate::bridges::hermes::list_provider_models`].
pub(super) async fn discover_agent_models(id: &str, cwd: &str) -> (ModelList, Option<String>) {
    match id {
        "opencode" => (discover_opencode_models().await, None),
        "grok-build" => {
            // The key Grok is given, read once, so its refusal is noted
            // against that key.
            let key = crate::providers::keys::get_key("grok");
            let keys = cli_auth::keys_fingerprint_given(id, "grok", key.as_deref());
            let res = crate::bridges::grok_cli::list_models(cwd, key).await;
            (
                probe_models(id, note_probe_verdict_against(id, keys, res))
                    .into_iter()
                    .map(|m| (m.id, m.name))
                    .collect(),
                None,
            )
        }
        "github-copilot" => (
            probe_models(
                id,
                note_probe_verdict(id, crate::bridges::github_copilot::list_models(cwd).await),
            ),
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
            let (mut ms, current) = match crate::bridges::hermes::list_provider_models().await {
                Ok(found) => found,
                Err(e) => {
                    tracing::debug!(target: "hermes.discover", "discover hermes: no inventory: {e:#}");
                    Default::default()
                }
            };
            tracing::debug!(target: "hermes.discover", "discover hermes: inventory → {} models, current={current:?}", ms.len());
            if ms.is_empty() {
                tracing::debug!(target: "hermes.discover", "discover hermes: fallback session probe…");
                ms = probe_models(id, crate::bridges::hermes::list_models(cwd).await);
                tracing::debug!(target: "hermes.discover", "discover hermes: session probe → {} models", ms.len());
            }
            (ms.into_iter().map(|m| (m.id, m.name)).collect(), current)
        }
        "pi-agent" => (
            probe_models(
                id,
                note_probe_verdict(id, crate::bridges::pi::list_models(cwd).await),
            )
            .into_iter()
            .map(|m| (m.id, m.name))
            .collect(),
            None,
        ),
        // Every agent the generic ACP bridge drives: a throwaway session's
        // model list (refused while signed out, which the scan notes).
        _ => match crate::bridges::acp_agent::profile(id) {
            Some(profile) => (
                probe_models(
                    id,
                    note_probe_verdict(
                        id,
                        crate::bridges::acp_agent::list_models(profile, cwd).await,
                    ),
                )
                .into_iter()
                .map(|m| (m.id, m.name))
                .collect(),
                None,
            ),
            None => (Vec::new(), None),
        },
    }
}

/// Probe every installed live-probe agent's models at startup, all at once,
/// so the renderer's startup preload (`ui/src/lib/startup-models.ts`, which
/// holds the splash for them) finds each one probed, or joins its probe
/// still running instead of starting a second. A list an earlier start kept
/// on disk answers the preload at once meanwhile, until the probe here
/// replaces it. Each agent is probed on its own: one that hangs or fails
/// holds up no other and keeps the list it had. Agents that aren't installed
/// are skipped.
pub async fn prewarm_agent_models() {
    let started = Instant::now();
    let installed: Vec<&'static str> = tokio::task::spawn_blocking(|| {
        LIVE_PROBE_AGENTS
            .iter()
            .copied()
            .filter(|id| agent_installed(id))
            .collect()
    })
    .await
    .unwrap_or_default();
    let probed = futures_util::future::join_all(
        installed
            .iter()
            .map(|&id| async move { (id, probe_agent(id, "", false).await) }),
    )
    .await;
    let (found, missed): (Vec<_>, Vec<_>) = probed
        .iter()
        .partition(|(_, entry)| !entry.known.last_probe_failed);
    tracing::info!(
        target: "agent_models",
        found = ?found.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        missed = ?missed.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        took_ms = started.elapsed().as_millis() as u64,
        "probed the installed agents' model lists at startup"
    );
}

/// CLI agents whose model lineup comes from a live local probe (the match arms
/// in [`discover_agent_models`]) rather than the remote catalog. Excluded from
/// the remote-catalog prewarm — there is nothing on fleetify.dev/api to warm for
/// them; [`prewarm_agent_models`] probes them instead.
const LIVE_PROBE_AGENTS: &[&str] = &[
    "opencode",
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
///
/// OpenCode 2's commands talk to a background service, which they start when
/// none runs and which keeps running after them; `--standalone` gives the
/// command a private server that ends with it. Should OpenCode refuse the
/// flag (OpenCode 1 has no such flag), the list is asked for again without it.
async fn discover_opencode_models() -> ModelList {
    // Never by the bare name: that may be OpenCode's desktop app.
    let Some(bin) = cli_auth::resolve_bin("opencode", "opencode") else {
        return Vec::new();
    };
    let out = match opencode_models(&bin, &["models", "--standalone"]).await {
        Some(Ok(out)) => out,
        Some(Err(())) => match opencode_models(&bin, &["models"]).await {
            Some(Ok(out)) => out,
            _ => return Vec::new(),
        },
        None => return Vec::new(),
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.contains('/'))
        .map(|id| (id.to_string(), prettify_model_label(id)))
        .collect()
}

/// Run `opencode <args>`: its output when it succeeds, `Err` when it exits
/// with a failure, `None` when it can't start or takes longer than 15 s.
async fn opencode_models(bin: &str, args: &[&str]) -> Option<Result<std::process::Output, ()>> {
    // npm ships a `.cmd` shim on Windows. It too is spawned as itself: Rust
    // runs a `.cmd` or `.bat` through cmd.exe with the escaping a batch file
    // needs (`spawn::argv_for`).
    let mut cmd = tokio_command(bin);
    cmd.args(args).kill_on_drop(true);
    let line = format!("opencode {}", args.join(" "));
    match tokio::time::timeout(Duration::from_secs(15), cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => Some(Ok(o)),
        Ok(Ok(o)) => {
            tracing::info!(target: "agent_models", agent = "opencode", "`{line}` exited with {}", o.status);
            Some(Err(()))
        }
        Ok(Err(e)) => {
            tracing::debug!(target: "agent_models", agent = "opencode", "couldn't run `{line}`: {e}");
            None
        }
        Err(_) => {
            tracing::info!(target: "agent_models", agent = "opencode", "`{line}` didn't answer in 15s");
            None
        }
    }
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
