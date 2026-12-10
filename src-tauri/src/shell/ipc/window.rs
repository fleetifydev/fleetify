//! The main window's controls, size and taskbar icon.

use tauri::Manager;

use crate::shell::startup_window::MAIN_WINDOW;
use crate::shell::window_size;

// ── window controls ──────────────────────────────────────────────
/// The main window, for the window controls below. Looked up as a window:
/// `get_webview_window` finds a window only while every webview in it has
/// the window's label, so not while the Browser panel's child webview is
/// attached.
fn main_window(app: &tauri::AppHandle) -> Option<tauri::Window> {
    app.get_window(MAIN_WINDOW)
}

#[tauri::command]
pub async fn window_start_dragging(app: tauri::AppHandle) -> serde_json::Value {
    if let Some(w) = main_window(&app) {
        let _ = w.start_dragging();
    }
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn window_minimize(app: tauri::AppHandle) -> serde_json::Value {
    if let Some(w) = main_window(&app) {
        let _ = w.minimize();
    }
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn window_maximize(app: tauri::AppHandle) -> serde_json::Value {
    if let Some(w) = main_window(&app) {
        let _ = if w.is_maximized().unwrap_or(false) {
            w.unmaximize()
        } else {
            w.maximize()
        };
    }
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn window_close(app: tauri::AppHandle) -> serde_json::Value {
    if let Some(w) = main_window(&app) {
        let _ = w.close();
    }
    serde_json::json!({ "ok": true })
}

/// Asks the OS to draw the user to the main window: a taskbar flash on
/// Windows, a Dock bounce on macOS, the urgency hint on Linux. `Critical`
/// lasts until the window is focused, since an agent waiting for approval
/// stays blocked until then.
#[tauri::command]
pub async fn window_request_attention(app: tauri::AppHandle) -> serde_json::Value {
    if let Some(w) = main_window(&app) {
        let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
    }
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn window_set_size(
    app: tauri::AppHandle,
    width: f64,
    height: f64,
    center: Option<bool>,
    animate: Option<bool>,
) -> serde_json::Value {
    if let Some(w) = main_window(&app) {
        // macOS: grow or shrink to the new size around the middle of the
        // screen the way the system resizes its own windows, animated
        // (onboarding's small window opening into the main shell), rather
        // than jumping there. Queued on the main dispatch queue, not run
        // inside the event loop's handler: the resize redraws the window,
        // and a redraw from inside that handler waits on the handler's own
        // lock (a deadlock that froze the window).
        #[cfg(target_os = "macos")]
        if animate.unwrap_or(false) && center.unwrap_or(false) {
            let win = w.clone();
            dispatch2::DispatchQueue::main()
                .exec_async(move || animate_to_centre(&win, width, height));
            remember_size(width, height);
            return serde_json::json!({ "ok": true });
        }
        #[cfg(not(target_os = "macos"))]
        let _ = animate;
        let _ = w.set_size(tauri::LogicalSize::new(width, height));
        remember_size(width, height);
        // Each screen mode has its own size (760×740 onboarding vs 1500×960
        // main), so the window must recenter on every resize or it stays
        // pinned to its previous top-left.
        if center.unwrap_or(false) {
            // Center on the current monitor using the TARGET size: set_size()
            // above is asynchronous on every platform (GTK on Linux, the main
            // queue on macOS), so w.center() would read the stale pre-resize
            // size and leave the window where the old size was centered.
            match w.current_monitor() {
                Ok(Some(monitor)) => {
                    let _ = w.set_position(window_size::centered_on(&monitor, width, height));
                }
                // No monitor info (rare) — fall back to the built-in.
                _ => {
                    let _ = w.center();
                }
            }
        }
    }
    serde_json::json!({ "ok": true })
}

/// Best effort: without it the next launch opens at the first size.
fn remember_size(width: f64, height: f64) {
    let home = fleetify_core::fleetify_home();
    if std::fs::create_dir_all(&home).is_ok() {
        let _ = std::fs::write(
            home.join(window_size::WINDOW_SIZE_FILE),
            window_size::window_size_json(width, height),
        );
    }
}

/// Resizes `w` to `width`×`height` (points), centred on the screen it is on,
/// animated by AppKit (the window's animator, which runs the animation on its
/// own timers instead of blocking until it ends). The window has no title bar
/// of its own (the content runs under the traffic lights), so its frame is its
/// content. Main thread only, outside the event loop's handler.
#[cfg(target_os = "macos")]
fn animate_to_centre(w: &tauri::Window, width: f64, height: f64) {
    use objc2_app_kit::NSAnimatablePropertyContainer;
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    let Ok(ptr) = w.ns_window() else {
        let _ = w.set_size(tauri::LogicalSize::new(width, height));
        return;
    };
    // SAFETY: run on the main thread (the main dispatch queue), and the
    // pointer is the NSWindow the window owns, alive while `w` is.
    let ns_window: &objc2_app_kit::NSWindow = unsafe { &*ptr.cast() };
    let Some(screen) = ns_window.screen() else {
        let _ = w.set_size(tauri::LogicalSize::new(width, height));
        return;
    };
    let s = screen.frame();
    // Screen coordinates run up from the bottom; centring is the same either way.
    let origin = NSPoint::new(
        s.origin.x + ((s.size.width - width) / 2.0).max(0.0),
        s.origin.y + ((s.size.height - height) / 2.0).max(0.0),
    );
    ns_window
        .animator()
        .setFrame_display(NSRect::new(origin, NSSize::new(width, height)), true);
}

// ── taskbar icon (system-theme-aware swap) ───────────────────────
// Light system theme ⇒ light OS taskbar ⇒ use the DARK logo (visible
// against light). Dark system theme ⇒ dark taskbar ⇒ use the LIGHT
// logo. The renderer detects via `matchMedia("(prefers-color-scheme:
// dark)")` and calls this on mount + on change.
//
// PNGs are embedded at compile time so the swap doesn't depend on
// the app's working directory or the bundle's resource layout.
const ICON_LIGHT_PNG: &[u8] = include_bytes!("../../../icons/logo-mark-light.png");
const ICON_DARK_PNG: &[u8] = include_bytes!("../../../icons/logo-mark-dark.png");

/// Whether closing the main window keeps Fleetify running here, as the
/// close handler decides it (shell::lifecycle::can_keep_running): on
/// Windows only while the notification-area icon is there, on macOS
/// always, on Linux never. Settings → General → Window says where Fleetify
/// stays, or, when the icon couldn't be added, that closing the window
/// quits.
#[tauri::command]
pub async fn window_can_keep_running() -> bool {
    crate::shell::lifecycle::can_keep_running(
        crate::shell::lifecycle::PLATFORM,
        crate::shell::tray::ready(),
    )
}

/// Puts the main window in the app's own light or dark look ("light" /
/// "dark"), or back on the system's ("system"). On macOS the window's
/// see-through sidebar material follows the window's look, so with the app in
/// light and the Mac in dark the sidebar would otherwise show a dark blur
/// under light text colours. Elsewhere this changes the title bar's look, if
/// any.
#[tauri::command]
pub async fn window_set_appearance(app: tauri::AppHandle, mode: String) -> bool {
    use tauri::Manager;
    let theme = match mode.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    match app.get_webview_window(crate::shell::startup_window::MAIN_WINDOW) {
        Some(window) => window.set_theme(theme).is_ok(),
        None => false,
    }
}

#[tauri::command]
pub async fn window_set_taskbar_icon(app: tauri::AppHandle, variant: String) -> serde_json::Value {
    let bytes: &[u8] = match variant.as_str() {
        "light" => ICON_LIGHT_PNG,
        "dark" => ICON_DARK_PNG,
        other => {
            return serde_json::json!({
                "ok": false,
                "error": format!("unknown variant: {other} (expected 'light' or 'dark')")
            });
        }
    };
    let Some(w) = main_window(&app) else {
        return serde_json::json!({ "ok": false, "error": "main window not found" });
    };
    let image = match tauri::image::Image::from_bytes(bytes) {
        Ok(img) => img,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("decode failed: {e}") });
        }
    };
    match w.set_icon(image) {
        Ok(()) => serde_json::json!({ "ok": true, "variant": variant }),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_controls_look_the_main_window_up_as_a_window() {
        // Drag, minimize, maximize, close, resize and the taskbar icon go
        // through main_window(). get_webview_window would find no window
        // while the Browser panel's child webview is attached (see
        // focus_main_window in lib.rs). Whitespace removed, so line wrapping
        // doesn't matter; the needle is built at run time, so this test
        // never matches itself.
        let source: String = include_str!("window.rs").split_whitespace().collect();
        let wanted = format!(
            "fn{}(app:&tauri::AppHandle)->Option<tauri::Window>{{app.{}(MAIN_WINDOW)}}",
            "main_window", "get_window"
        );
        assert!(
            source.contains(&wanted),
            "main_window must be app.get_window(MAIN_WINDOW), a tauri::Window"
        );
    }
}
