//! The caches behind the provider endpoints: the last CLI agent scan and
//! the HTTP providers' health. They live on `AppState`, so services read
//! them without going through the router.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::RwLock;

use crate::providers::cli_auth;

/// In-memory cache of the most recent CLI agent scan. Backend warms it
/// at startup; the endpoints rescan once it's older than
/// `routers::providers::AGENT_SCAN_MAX_AGE`; install / login / key changes invalidate it.
///
/// It holds what the credentials say. Every read also applies what the
/// agents themselves said since (`cli_auth::apply_sign_in_verdicts`), so an
/// agent that refused to start shows as signed out at once.
#[derive(Clone, Default)]
pub struct AgentScanCache {
    inner: Arc<RwLock<Option<TimedScan>>>,
}

/// A scan and when it was taken.
struct TimedScan {
    at: Instant,
    scan: HashMap<String, Value>,
}

/// A scan as it should be read: with the agents' own sign-in verdicts.
pub(crate) fn with_sign_in_verdicts(mut scan: HashMap<String, Value>) -> HashMap<String, Value> {
    cli_auth::apply_sign_in_verdicts(&mut scan);
    scan
}

impl AgentScanCache {
    /// The last scan, however old (Auto routing and the default-agent pick
    /// would rather use a stale scan than wait for a new one).
    pub async fn get(&self) -> Option<HashMap<String, Value>> {
        let scan = self.inner.read().await.as_ref().map(|t| t.scan.clone());
        scan.map(with_sign_in_verdicts)
    }

    /// The last scan if it's younger than `max_age`.
    pub async fn get_fresh(&self, max_age: Duration) -> Option<HashMap<String, Value>> {
        let scan = self
            .inner
            .read()
            .await
            .as_ref()
            .filter(|t| t.at.elapsed() < max_age)
            .map(|t| t.scan.clone());
        scan.map(with_sign_in_verdicts)
    }

    pub async fn set(&self, snapshot: HashMap<String, Value>) {
        *self.inner.write().await = Some(TimedScan {
            at: Instant::now(),
            scan: snapshot,
        });
    }

    pub async fn invalidate(&self) {
        *self.inner.write().await = None;
    }
}

/// Per-provider health snapshot recorded by the boot warm-up and the
/// user-driven Test button. Reads land in `/api/providers/health` so
/// the renderer can paint status pills without firing its own probe
/// fan-out on every Settings mount.
#[derive(Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HealthSnapshot {
    /// Key absent — `connected = false` in `ProvidersConfig`, so we
    /// don't even try to dial the upstream.
    NoKey,
    /// Live round-trip succeeded. `latency_ms` is the end-to-end
    /// reqwest timing; `model_count` is the number of entries the
    /// provider's `/models` endpoint returned (None for providers
    /// without a list endpoint, e.g. fixed-lineup APIs).
    Ok {
        latency_ms: u64,
        model_count: Option<usize>,
    },
    /// Live round-trip failed. `code` mirrors the existing renderer
    /// strings ("AUTH", "NETWORK", "TIMEOUT", "NOT_FOUND") so the
    /// chip pill renders identically. `message` is the short upstream
    /// error body when one is available.
    Failed {
        code: String,
        message: Option<String>,
    },
}

/// Twin of `AgentScanCache` but for HTTP providers — populated by the
/// boot-time warm-up hook in the Tauri shell. Lives on `AppState` so
/// both the public `/api/providers/health` endpoint and the
/// `providers_*` IPC layer can read+invalidate it.
#[derive(Clone, Default)]
pub struct HttpHealthCache {
    inner: Arc<RwLock<Option<HashMap<String, HealthSnapshot>>>>,
}

impl HttpHealthCache {
    pub async fn get(&self) -> Option<HashMap<String, HealthSnapshot>> {
        self.inner.read().await.clone()
    }

    pub async fn set(&self, snapshot: HashMap<String, HealthSnapshot>) {
        *self.inner.write().await = Some(snapshot);
    }

    pub async fn invalidate(&self) {
        *self.inner.write().await = None;
    }
}
