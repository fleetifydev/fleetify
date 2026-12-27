//! The lock on Fleetify's home (`fleetify_desktop::single_instance`), which a
//! native app of the same home takes too. Tauri's own single-instance plugin
//! sees only another copy of this app, and only on this desktop session.
//!
//! In release builds: development instances share a home where the developer
//! has them do so.

use std::sync::{Mutex, PoisonError};

use fleetify_desktop::single_instance::{self, HomeLock, LockError, Start};
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use super::lifecycle;

static HOME: Mutex<Option<HomeLock>> = Mutex::new(None);

/// What becomes of this start.
pub enum Taken {
    GoesOn,
    /// Another app on this home shows itself now: this one ends.
    HandedOver,
    /// Another one has the home, but doesn't answer.
    Held,
}

/// Takes the home for this process, or has the app that has it show itself.
/// Before anything there is written. After an update the new process begins
/// while the old one still ends: that is waited for.
pub fn take(app: &AppHandle) -> Taken {
    if cfg!(debug_assertions) {
        return Taken::GoesOn;
    }
    let folder = fleetify_core::fleetify_home();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut home = match single_instance::start(&folder, &args) {
        Ok(Start::First(home)) => home,
        Ok(Start::HandedOver) => return Taken::HandedOver,
        Err(LockError::Held) => return Taken::Held,
        // The log isn't up yet.
        Err(LockError::Io(error)) => {
            eprintln!(
                "Fleetify's home couldn't be locked, so another app may open it too: {error}"
            );
            return Taken::GoesOn;
        }
    };
    let app = app.clone();
    let opened = home.on_start(&folder, move |_| {
        let shows = app.clone();
        // It isn't on the main thread.
        let _ = app.run_on_main_thread(move || lifecycle::open_main_window(&shows));
    });
    if let Err(error) = opened {
        eprintln!("starting Fleetify again won't show this window: {error}");
    }
    *HOME.lock().unwrap_or_else(PoisonError::into_inner) = Some(home);
    Taken::GoesOn
}

/// Says that another app has the home, then quits. Two at once would cut off
/// each other's turns.
pub fn report_held(app: &AppHandle) {
    let quits = app.clone();
    app.dialog()
        .message(
            "Another Fleetify has its folder open, but doesn't answer. Quit it, then open \
             Fleetify again.",
        )
        .title("Fleetify is already running")
        .kind(MessageDialogKind::Error)
        .show(move |_| quits.exit(1));
}

/// The app is about to end, or to start anew: who starts it now waits until this
/// process is gone. The home stays its own until then.
pub fn leaves() {
    let mut home = HOME.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(home) = &mut *home {
        home.leaves();
    }
}
