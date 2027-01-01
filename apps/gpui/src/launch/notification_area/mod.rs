//! Closing the window on Windows leaves Fleetify running, and the agents with it,
//! while the setting for that is on. Its icon in the notification area opens the
//! window again, and quits.
//!
//! On macOS the Dock does that. On Linux closing the window quits: not every desktop
//! shows such an icon, and without one nothing would open the window again.

#[cfg(windows)]
mod icon;
#[cfg(any(windows, test))]
mod mark;

use fleetify_desktop::config::{switch_from, Switch};
use serde_json::Value;

#[cfg(windows)]
pub use self::icon::Icon;

/// What the user picks at the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Asked {
    Open,
    Restart,
    Quit,
}

/// Whether Fleetify keeps running when its window closes, as `settings` have it.
/// Without its icon, nothing would open the window again or quit.
pub fn keeps_running(settings: &Value, has_icon: bool) -> bool {
    has_icon && switch_from(settings, Switch::KeepRunning)
}

/// There is none on the other systems.
#[cfg(not(windows))]
pub enum Icon {}

#[cfg(not(windows))]
impl Icon {
    pub fn add(
        _: impl Fn(Asked) + Send + 'static,
        _: impl Fn() -> bool + Send + 'static,
    ) -> Option<Self> {
        None
    }

    pub fn is_there(&self) -> bool {
        match *self {}
    }

    pub fn leaves(&self) {
        match *self {}
    }

    pub fn hide(&self, _: &gpui::Window, _: &mut gpui::App) -> bool {
        match *self {}
    }

    pub fn show(&self, _: &gpui::Window, _: &mut gpui::App) {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn closing_the_window_keeps_fleetify_running_by_default() {
        assert!(keeps_running(&json!({}), true));
        assert!(keeps_running(&json!({ "keepRunningOnClose": true }), true));
        // No settings that could be read.
        assert!(keeps_running(&Value::Null, true));
    }

    #[test]
    fn only_a_saved_false_turns_it_off() {
        assert!(!keeps_running(
            &json!({ "keepRunningOnClose": false }),
            true
        ));
        // Not a bool: on, as Settings shows it.
        for odd in [json!("false"), json!(0), json!(null)] {
            assert!(keeps_running(&json!({ "keepRunningOnClose": odd }), true));
        }
    }

    #[test]
    fn without_the_icon_closing_the_window_quits() {
        for on in [true, false] {
            assert!(!keeps_running(&json!({ "keepRunningOnClose": on }), false));
        }
        assert!(!keeps_running(&json!({}), false));
    }

    #[test]
    fn the_first_close_is_like_every_other() {
        // 0.3.0 asked on the first close, and saved that it had. A settings file may
        // still say so.
        for asked in [true, false] {
            assert!(keeps_running(
                &json!({ "keepRunningNoticeShown": asked }),
                true
            ));
        }
    }
}
