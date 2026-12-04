//! The model id that asks a routing service to route, per service, as the
//! user set it in Settings → Routers.
//!
//! - **Requesty** routes by a routing policy the user creates in its console
//!   (`policy/<name>`); it refuses any alias of its own (`smart-task` is an
//!   "Invalid model ID"), so it has no default.
//! - **LiteLLM** routes by the auto router its proxy's config names; the
//!   default is `auto_router`.
//! - **OpenRouter** routes by `openrouter/auto-code`, its Auto Router for
//!   coding agents, unless the user names another (`openrouter/auto` routes
//!   mixed work).
//!
//! Kept in `<fleetify_home>/routing-models.json`, beside FLEET.md, and read
//! once into memory. The unit tests never read the file.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

const FILE: &str = "routing-models.json";

fn cell() -> &'static RwLock<HashMap<String, String>> {
    static MODELS: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    MODELS.get_or_init(|| {
        #[cfg(test)]
        let models = HashMap::new();
        #[cfg(not(test))]
        let models = read(&fleetify_core::fleetify_home());
        RwLock::new(models)
    })
}

/// The routing models kept under `home`.
pub fn read(home: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(home.join(FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// The routing model the user set for `router`, if any.
pub fn get(router: &str) -> Option<String> {
    cell()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(router)
        .cloned()
}

/// Every routing model the user set, by router.
pub fn all() -> HashMap<String, String> {
    cell().read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Keep `model` as `router`'s routing model under `home`; an empty one
/// removes it.
pub fn set(home: &Path, router: &str, model: &str) -> std::io::Result<()> {
    let mut models = cell().write().unwrap_or_else(|e| e.into_inner());
    let model = model.trim();
    if model.is_empty() {
        models.remove(router);
    } else {
        models.insert(router.to_string(), model.to_string());
    }
    std::fs::create_dir_all(home)?;
    let body = serde_json::to_string_pretty(&*models).map_err(std::io::Error::other)?;
    std::fs::write(home.join(FILE), body)
}
