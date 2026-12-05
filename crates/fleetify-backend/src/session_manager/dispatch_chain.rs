//! Dispatch chain ancestry per session, for refusing cycles and capping depth.

use super::*;

impl SessionManager {
    /// Max depth a single dispatch chain can reach. Counts every hop
    /// from the originating session — agent A → B → C is depth 2 (chain
    /// is `[A, B]` when C is evaluated). Tuned to match the Python
    /// `_MAX_DISPATCH_CHAIN_DEPTH`.
    pub const MAX_DISPATCH_CHAIN_DEPTH: usize = 5;

    /// Set the ancestry chain on `session_id`. Read by the internal
    /// dispatch endpoint to refuse cycles / depth overflow before the
    /// target's bridge spawns.
    pub fn set_dispatch_chain(&self, session_id: &str, chain: Vec<String>) {
        self.dispatch_chains
            .lock()
            .insert(session_id.to_string(), chain);
    }

    pub fn get_dispatch_chain(&self, session_id: &str) -> Vec<String> {
        self.dispatch_chains
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn clear_dispatch_chain(&self, session_id: &str) {
        self.dispatch_chains.lock().remove(session_id);
    }
}
