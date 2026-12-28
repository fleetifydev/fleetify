#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use fleetify_backend::intelligence::BasicIntelligence;
use fleetify_host::backend::AppParts;
use fleetify_host::updates::UpdatesFrom;
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    // ssh runs this program again to ask for a password (remote connections):
    // it answers through the running one and does nothing else.
    if let Some(code) = fleetify_backend::services::remote::askpass::run_if_requested() {
        std::process::exit(code);
    }
    let parts = AppParts {
        intelligence: Arc::new(BasicIntelligence),
        session_backends: Vec::new(),
    };
    // Another build names the channel that its releases are in.
    fleetify_gpui::run(parts, UpdatesFrom::Nowhere)
}
