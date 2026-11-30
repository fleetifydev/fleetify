#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Tauri v2: keep main.rs trivial; all logic lives in lib.rs `run()` so the
// desktop and mobile entry points stay identical.
fn main() {
    // ssh runs this binary as its SSH_ASKPASS program (remote connections):
    // answer the prompt through the running app and exit before any UI starts.
    if let Some(code) = fleetify_backend::services::remote::askpass::run_if_requested() {
        std::process::exit(code);
    }
    fleetify_app_lib::run();
}
