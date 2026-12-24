//! Fleetify's app for Windows and Linux, on GPUI (docs/native/README.md).
//!
//! For now a skeleton: it boots the core in this process and shows the live
//! session list in a window that has none of the app's design yet.
//!
//! ```sh
//! FLEETIFY_HOME=~/.fleetify-native-1 FLEETIFY_BACKEND_PORT=8866 FLEETIFY_NOAUTH=1 \
//!     cargo run -p fleetify-gpui
//! ```
//!
//! `FLEETIFY_HOME` has to be set: until this app takes over from the Tauri one,
//! it must not open the installed app's database. `FLEETIFY_NOAUTH` (debug
//! builds only) runs it without a sign-in.

mod sessions;
mod theme;

use std::sync::Arc;

use anyhow::{ensure, Context as _};
use fleetify_desktop::events::EventSink;
use fleetify_host::backend::AppParts;
use fleetify_host::{environment, Host, HostOptions};
use fleetify_viewmodel::sessions::list::ListOptions;
use gpui::{px, size, App, AppContext as _, Application, Bounds, WindowBounds, WindowOptions};
use gpui_base::Root;
use serde_json::Value;

use crate::sessions::SessionTitles;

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
    let mut options = HostOptions::new(parts, Arc::new(LoggedEvents));
    // The settings and the log too: by default they are the installed app's.
    let home = fleetify_core::fleetify_home();
    options.data_dir = Some(home.join("app-data"));
    options.log_dir = Some(home.join("logs"));
    // First, since it panics without the display that the environment names.
    let app = application()?;
    let host = Host::boot(options).context("couldn't start Fleetify's core")?;

    let sessions = host.view_models("en-US", ListOptions::default()).sessions;
    let started = host.started();
    app.run(move |cx: &mut App| {
        gpui_base::init(cx);
        let bounds = Bounds::centered(None, size(px(MAIN_SIZE.0), px(MAIN_SIZE.1)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("com.fleetify.app".to_owned()),
            ..WindowOptions::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            window.set_window_title("Fleetify");
            let titles = cx.new(|cx| SessionTitles::new(sessions, started, window, cx));
            cx.new(|cx| Root::new(titles, window, cx))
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

/// Notes what the desktop services tell the app. Only the names: what comes
/// with an event may be the user's own.
struct LoggedEvents;

impl EventSink for LoggedEvents {
    fn emit(&self, event: &str, _payload: Value) {
        tracing::debug!(event, "app event");
    }
}
