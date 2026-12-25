//! Fleetify's app for Windows and Linux, on GPUI (docs/native/README.md).
//!
//! It boots the core in this process. Its window has the title bar and the
//! sidebar of today's app; the pages beside them aren't written yet.
//!
//! ```sh
//! FLEETIFY_HOME=~/.fleetify-native-1 FLEETIFY_BACKEND_PORT=8866 FLEETIFY_NOAUTH=1 \
//!     cargo run -p fleetify-gpui
//! ```
//!
//! `FLEETIFY_HOME` has to be set: until this app takes over from the Tauri one,
//! it must not open the installed app's database. `FLEETIFY_NOAUTH` (debug
//! builds only) runs it without a sign-in.

mod ask;
mod assets;
mod chat;
mod command_palette;
mod draft;
mod feedback;
mod fleet;
mod github;
mod library;
mod mcp;
mod overlays;
mod plugins;
mod remote;
mod routines;
mod session_actions;
mod settings;
mod shell;
mod sidebar;
mod state;
mod text_edges;
mod theme;
mod title_bar;
mod tour;
mod ui;

use std::sync::Arc;

use anyhow::{ensure, Context as _};
use fleetify_desktop::events::EventSink;
use fleetify_desktop::ollama;
use fleetify_host::agent_setup::AgentSetup;
use fleetify_host::backend::AppParts;
use fleetify_host::github::GitHubSetup;
use fleetify_host::routines::Routines;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::{environment, Host, HostOptions};
use gpui::{
    px, size, App, AppContext as _, Application, Bounds, WindowBounds, WindowDecorations,
    WindowOptions,
};
use gpui_base::Root;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::assets::Assets;
use crate::overlays::Overlays;
use crate::shell::Shell;
use crate::state::{AppState, Core};
use crate::theme::Picked;

/// The size of the app's main window (`MAIN_SIZE` in `ui/src/App.tsx`).
const MAIN_SIZE: (f32, f32) = (1500.0, 960.0);

/// Runs the app with what the binary picked, until its last window closes.
/// Call it from `main`, before anything starts a thread.
///
/// # Errors
///
/// When `FLEETIFY_HOME` isn't set, there is no display, or the core can't boot:
/// another app runs on that home, or the home can't be used. A backend that
/// fails to start is no error here: the window says so.
pub fn run(parts: AppParts) -> anyhow::Result<()> {
    environment::prepare();
    ensure!(
        std::env::var_os("FLEETIFY_HOME").is_some_and(|home| !home.is_empty()),
        "set FLEETIFY_HOME to a folder of its own"
    );
    let pulls = broadcast::Sender::new(PULL_EVENTS);
    let events = AppEvents {
        pulls: pulls.clone(),
    };
    let mut options = HostOptions::new(parts, Arc::new(events));
    // The settings and the log too: by default they are the installed app's.
    let home = fleetify_core::fleetify_home();
    let data_dir = home.join("app-data");
    options.data_dir = Some(data_dir.clone());
    options.log_dir = Some(home.join("logs"));
    // First, since it panics without the display that the environment names.
    let app = application()?.with_assets(Assets);
    let host = Host::boot(options).context("couldn't start Fleetify's core")?;

    let remembered = UiStateStore::open(&data_dir, host.handle().clone());
    let options = remembered.get().list_options();
    let models = host.view_models("en-US", options);
    let routines = Routines::new(
        host.client().clone(),
        &models,
        remembered.clone(),
        host.handle().clone(),
    );
    routines.start(host.started());
    let core = Core {
        sessions: models.sessions,
        chats: models.chats,
        agents: models.agents,
        client: host.client().clone(),
        services: host.services(),
        setup: AgentSetup::new(
            host.client().clone(),
            host.services(),
            host.handle().clone(),
        ),
        github: GitHubSetup::new(
            host.client().clone(),
            host.services(),
            remembered.clone(),
            host.handle().clone(),
        ),
        routines,
        pulls,
        started: host.started(),
        runtime: host.handle().clone(),
        remembered,
    };
    app.run(move |cx: &mut App| {
        gpui_base::init(cx);
        if let Err(error) = assets::load_fonts(cx) {
            tracing::error!(
                error = format!("{error:#}"),
                "couldn't load the app's fonts"
            );
        }
        text_edges::follow_desktop(cx);
        cx.set_global(Picked(core.remembered.get().theme));
        shell::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(MAIN_SIZE.0), px(MAIN_SIZE.1)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The app draws its own.
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("com.fleetify.app".to_owned()),
            ..WindowOptions::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            window.set_window_title("Fleetify");
            let overlays = cx.new(|_| Overlays::default());
            let state = cx.new(|cx| AppState::new(core, overlays, cx));
            let shell = cx.new(|cx| Shell::new(state, window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                tracing::error!(error = format!("{error:#}"), "couldn't open the window");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    // Not from `on_app_quit`, which gives up after 200 ms. On macOS, where the
    // app only runs in development, quitting ends the process before this.
    host.shutdown();
    Ok(())
}

/// GPUI, which without a display would run on with no window to be seen.
fn application() -> anyhow::Result<Application> {
    #[cfg(target_os = "linux")]
    ensure!(
        ["WAYLAND_DISPLAY", "DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|display| !display.is_empty())),
        "Fleetify needs a desktop: neither WAYLAND_DISPLAY nor DISPLAY is set"
    );
    Ok(gpui_platform::application())
}

/// How many things the pulls of models can say before the window hears them.
const PULL_EVENTS: usize = 1024;

/// Takes what the desktop services tell the app, and notes it. Only the names:
/// what comes with an event may be the user's own.
struct AppEvents {
    pulls: broadcast::Sender<Value>,
}

impl EventSink for AppEvents {
    fn emit(&self, event: &str, payload: Value) {
        if event == ollama::PULL_PROGRESS {
            // Nobody listens while no window shows them.
            let _ = self.pulls.send(payload);
            return;
        }
        tracing::debug!(event, "app event");
    }
}
