//! Fleetify's app for Windows and Linux, on GPUI (docs/native/README.md).
//!
//! It boots the core in this process and opens at the splash, from which the
//! user gets to the sign-in screen or to the app itself (`launch`).
//!
//! ```sh
//! FLEETIFY_HOME=~/.fleetify-native-1 FLEETIFY_BACKEND_PORT=8866 FLEETIFY_NOAUTH=1 \
//!     cargo run -p fleetify-gpui
//! ```
//!
//! `FLEETIFY_HOME` has to be set, unless the app came from a package
//! (scripts/native/package.mjs): a build of one's own must not open the installed
//! app's database. `FLEETIFY_NOAUTH` (debug
//! builds only) runs it without a sign-in.

mod ask;
mod assets;
mod chat;
mod command_palette;
mod draft;
mod failed_start;
mod feedback;
mod fleet;
mod github;
mod launch;
mod library;
mod mcp;
mod overlays;
mod panes;
mod plugins;
mod remote;
mod routines;
mod session_actions;
mod settings;
mod shell;
mod sidebar;
mod state;
mod terminal;
mod text_edges;
mod theme;
mod title_bar;
mod tour;
mod ui;
mod waiting;
mod workspace;

use std::sync::Arc;

use anyhow::Context as _;
use fleetify_desktop::events::EventSink;
use fleetify_desktop::ollama;
use fleetify_host::account::SignInEvent;
use fleetify_host::backend::AppParts;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::updates::UpdatesFrom;
use fleetify_host::{environment, paths, BootError, Host, HostOptions};
use gpui::{App, AppContext as _, Application};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};

use crate::assets::Assets;
use crate::launch::{Launch, Parts};
use crate::theme::Picked;

/// Runs the app with what the binary picked, until its last window closes, the user
/// quits at its icon in the notification area, or an update is in.
/// Call it from `main`, before anything starts a thread.
///
/// # Errors
///
/// When the app isn't installed and `FLEETIFY_HOME` isn't set, there is no
/// display or nothing to draw with, or the core can't boot: another app runs on that
/// home, and doesn't answer. The user was told then (`failed_start`). A backend that
/// fails to start is no error here: the window says so.
pub fn run(parts: AppParts, updates: UpdatesFrom) -> anyhow::Result<()> {
    failed_start::watch();
    environment::prepare();
    let ran = open(parts, updates);
    if let Err(error) = &ran {
        failed_start::tell(&format!("{error:#}"));
    }
    ran.context("Fleetify couldn't start")
}

fn open(parts: AppParts, updates: UpdatesFrom) -> anyhow::Result<()> {
    let folders = paths::folders().map_err(anyhow::Error::msg)?;
    let pulls = broadcast::Sender::new(PULL_EVENTS);
    let (sign_in_events, sign_ins) = mpsc::unbounded_channel();
    let events = AppEvents {
        pulls: pulls.clone(),
        sign_ins: sign_in_events,
    };
    let mut options = HostOptions::new(parts, Arc::new(events));
    options.data_dir = Some(folders.data.clone());
    options.log_dir = folders.log;
    options.updates = updates;
    // First, since it panics without the display that the environment names.
    let app = application()?.with_assets(Assets);
    let mut host = match Host::boot(options) {
        Err(BootError::HandedOver) => return Ok(()),
        host => host?,
    };

    let remembered = UiStateStore::open(&folders.data, host.handle().clone());
    let parts = Parts {
        link: host.link().clone(),
        remembered,
        pulls,
        sign_ins,
        starts: host.starts(),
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
        cx.set_global(Picked(parts.remembered.get().theme));
        shell::bind_keys(cx);
        // Its windows keep it.
        cx.new(|cx| Launch::new(parts, cx));
        cx.activate(true);
    });
    // Not from `on_app_quit`, which gives up after 200 ms. On macOS, where the
    // app only runs in development, quitting ends the process before this.
    host.shutdown();
    failed_start::ended_without_window()
}

/// GPUI, which without a display would run on with no window to be seen.
fn application() -> anyhow::Result<Application> {
    #[cfg(target_os = "linux")]
    anyhow::ensure!(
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
    sign_ins: mpsc::UnboundedSender<SignInEvent>,
}

impl EventSink for AppEvents {
    fn emit(&self, event: &str, payload: Value) {
        if event == ollama::PULL_PROGRESS {
            // Nobody listens while no window shows them.
            let _ = self.pulls.send(payload);
            return;
        }
        tracing::debug!(event, "app event");
        if event == SignInEvent::NAME {
            if let Some(event) = SignInEvent::read(&payload) {
                // Nobody listens once the app has quit.
                let _ = self.sign_ins.send(event);
            }
        }
    }
}
