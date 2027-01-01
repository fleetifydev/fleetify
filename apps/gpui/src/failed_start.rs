//! A start that fails before there is a window. Who starts the app from a menu sees
//! nothing of what it prints, so the system says it then.

use std::panic::{self, PanicHookInfo};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use fleetify_desktop::message;
use fleetify_host::failed_start;

static HAS_WINDOW: AtomicBool = AtomicBool::new(false);
static IS_TOLD: AtomicBool = AtomicBool::new(false);
/// Why a window couldn't be opened.
static NO_WINDOW: Mutex<Option<String>> = Mutex::new(None);

/// Tells the user of a panic too, as long as there is no window. Only of one on this
/// thread, which has to be the window's: the others don't keep it from opening.
pub fn watch() {
    let usual = panic::take_hook();
    let own = thread::current().id();
    panic::set_hook(Box::new(move |info| {
        usual(info);
        if thread::current().id() == own && !HAS_WINDOW.load(Ordering::Relaxed) {
            tell(said(info));
        }
    }));
}

fn said<'a>(info: &'a PanicHookInfo<'_>) -> &'a str {
    let payload = info.payload();
    let said = payload.downcast_ref::<&str>().copied();
    let said = said.or_else(|| payload.downcast_ref::<String>().map(String::as_str));
    said.unwrap_or("something in it broke")
}

/// Tells the user why the app doesn't start, once, and notes it in the log.
pub fn tell(why: &str) {
    if IS_TOLD.swap(true, Ordering::Relaxed) {
        return;
    }
    let why = failed_start::note(why);
    let said = message::show("Fleetify", &format!("Fleetify couldn't start: {why}"));
    if let Err(error) = said {
        eprintln!("the system couldn't show why Fleetify didn't start: {error}");
    }
}

/// There is a window, which says everything from now on.
pub fn has_window() {
    HAS_WINDOW.store(true, Ordering::Relaxed);
}

/// A window couldn't be opened, and the app is about to end.
pub fn has_no_window(why: &anyhow::Error) {
    let why = format!("it couldn't open its window: {why:#}");
    *NO_WINDOW.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
}

/// Whether the app ended since it couldn't open a window.
pub fn ended_without_window() -> anyhow::Result<()> {
    let why = NO_WINDOW
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    why.map_or(Ok(()), |why| Err(anyhow::anyhow!(why)))
}
