#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use fleetify_backend::intelligence::BasicIntelligence;
use fleetify_host::backend::AppParts;
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    // ssh runs this program again to ask for a password (remote connections):
    // it answers through the running one and does nothing else.
    if let Some(code) = fleetify_backend::services::remote::askpass::run_if_requested() {
        std::process::exit(code);
    }
    fleetify_gpui::run(AppParts {
        intelligence: Arc::new(BasicIntelligence),
        session_backends: Vec::new(),
    })
}
