//! The main window's size and placement: the size it opens at (the last one
//! it had, kept in `fleetify_home()`) and the top-left that centers it on a
//! monitor. Used by setup() in lib.rs and the `window_set_size` command.

/// Logical top-left that centers a `width`×`height` window on a monitor whose
/// logical origin is (`mon_x`,`mon_y`) and logical size is (`mon_w`,`mon_h`).
///
/// Centers using the **target** size, not the window's current size. On
/// Linux/X11 `set_size()` is asynchronous, so a `WebviewWindow::center()`
/// issued immediately after a resize reads the still-stale outer size and
/// places a just-grown window to the bottom-right. Computing placement from
/// the size we're about to apply makes it correct regardless of when the GTK
/// resize lands. macOS has the same race: tao queues the resize on the main
/// queue (`set_content_size_async`), so `center()` there also reads the old
/// size, and AppKit's `-[NSWindow center]` sits the window above the middle
/// on purpose. Clamps non-negative so a window larger than the monitor pins
/// to the monitor origin rather than running off the top-left.
fn centered_top_left(
    mon_x: f64,
    mon_y: f64,
    mon_w: f64,
    mon_h: f64,
    width: f64,
    height: f64,
) -> (f64, f64) {
    (
        mon_x + ((mon_w - width) / 2.0).max(0.0),
        mon_y + ((mon_h - height) / 2.0).max(0.0),
    )
}

/// Logical top-left that centers a `width`×`height` window on `monitor`.
/// The window has no title bar of its own on any platform (macOS overlays
/// its traffic lights on the content), so its outer size is its inner size.
pub(crate) fn centered_on(
    monitor: &tauri::Monitor,
    width: f64,
    height: f64,
) -> tauri::LogicalPosition<f64> {
    let scale = monitor.scale_factor();
    let mpos = monitor.position().to_logical::<f64>(scale);
    let msize = monitor.size().to_logical::<f64>(scale);
    let (x, y) = centered_top_left(mpos.x, mpos.y, msize.width, msize.height, width, height);
    tauri::LogicalPosition::new(x, y)
}

/// File in `fleetify_home()` that keeps the main window's last size, so the
/// next launch opens at the screen it left (setup() in lib.rs): a launch into
/// the main shell doesn't open small and jump.
pub(crate) const WINDOW_SIZE_FILE: &str = "window-size.json";

/// What `window_set_size` (ipc) writes to [`WINDOW_SIZE_FILE`].
pub(crate) fn window_size_json(width: f64, height: f64) -> String {
    serde_json::json!({ "width": width, "height": height }).to_string()
}

/// The size a [`WINDOW_SIZE_FILE`] holds, if it is a sane one; anything else
/// (missing, unreadable, hand-edited) opens at the first-launch size.
pub(crate) fn parse_window_size(text: &str) -> Option<(f64, f64)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let width = v.get("width")?.as_f64()?;
    let height = v.get("height")?.as_f64()?;
    let sane = |x: f64| x.is_finite() && (400.0..=8000.0).contains(&x);
    (sane(width) && sane(height)).then_some((width, height))
}

/// The main window's size for this launch: the last one it had, else
/// `first_launch`.
pub(crate) fn startup_window_size(first_launch: (f64, f64)) -> (f64, f64) {
    std::fs::read_to_string(fleetify_core::fleetify_home().join(WINDOW_SIZE_FILE))
        .ok()
        .and_then(|text| parse_window_size(&text))
        .unwrap_or(first_launch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_top_left_uses_target_size_and_clamps() {
        // 1920×1080 monitor at origin, centering the 1500×960 main window.
        assert_eq!(
            centered_top_left(0.0, 0.0, 1920.0, 1080.0, 1500.0, 960.0),
            (210.0, 60.0)
        );
        // A second monitor offset (logical origin x=1920) is respected.
        let (x, _) = centered_top_left(1920.0, 0.0, 1920.0, 1080.0, 1500.0, 960.0);
        assert_eq!(x, 2130.0);
        // A window larger than the monitor clamps to the origin (never negative).
        assert_eq!(
            centered_top_left(0.0, 0.0, 1000.0, 800.0, 1500.0, 960.0),
            (0.0, 0.0)
        );
        // Regression for the Linux bottom-right bug: placement must use the
        // TARGET width (1500 → x=210), NOT the stale pre-resize width (760 →
        // x=580), which let the grown window spill off toward the right.
        let (stale_x, _) = centered_top_left(0.0, 0.0, 1920.0, 1080.0, 760.0, 740.0);
        let (correct_x, _) = centered_top_left(0.0, 0.0, 1920.0, 1080.0, 1500.0, 960.0);
        assert_eq!(stale_x, 580.0);
        assert!(
            correct_x < stale_x,
            "centering the target size must sit left of the stale-size placement"
        );
    }

    #[test]
    fn a_remembered_window_size_is_read_back_only_when_sane() {
        assert_eq!(
            parse_window_size(r#"{"width":1500,"height":960}"#),
            Some((1500.0, 960.0))
        );
        // What window_set_size writes reads back as the same size.
        assert_eq!(
            parse_window_size(&window_size_json(760.0, 740.0)),
            Some((760.0, 740.0))
        );
        // Anything else opens at the first-launch size instead.
        for bad in [
            "",
            "not json",
            r#"{"width":1500}"#,
            r#"{"width":"1500","height":960}"#,
            r#"{"width":10,"height":960}"#,
            r#"{"width":1500,"height":99999}"#,
        ] {
            assert_eq!(parse_window_size(bad), None, "{bad}");
        }
    }

    #[test]
    fn centered_top_left_shrinks_around_the_middle_on_any_monitor() {
        // The macOS bug: signing out shrank the 1500×960 main window to the
        // 760×740 sign-in screen around the old size's corner (x=530) on a
        // 2560×1440 display. The target size puts it in the middle.
        assert_eq!(
            centered_top_left(0.0, 0.0, 2560.0, 1440.0, 760.0, 740.0),
            (900.0, 350.0)
        );
        // A display left of and above the main one has a negative origin.
        assert_eq!(
            centered_top_left(-1728.0, -84.0, 1728.0, 1117.0, 760.0, 740.0),
            (-1244.0, 104.5)
        );
    }
}
