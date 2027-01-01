//! Tells the user something with what the system has for it, when the app has no
//! window to say it in. Who starts an app from a menu sees nothing of what it prints.

use std::sync::mpsc;
use std::thread;

/// Shows `text` under `title`. On Windows it returns once the user has read it, and
/// elsewhere once it is on its way.
///
/// # Errors
///
/// Why the system doesn't show it. On macOS nothing does: the app there always has a
/// window.
pub fn show(title: &str, text: &str) -> Result<(), String> {
    let (title, text) = (title.to_owned(), text.to_owned());
    let (tell, told) = mpsc::channel();
    // On a thread of its own: what it has to wait for mustn't reach the caller, who may
    // be in the middle of a panic.
    let shows = thread::Builder::new().name("message".to_owned());
    shows
        .spawn(move || {
            let _ = tell.send(system::show(&title, &text));
        })
        .map_err(|error| error.to_string())?;
    system::wait(&told).unwrap_or_else(|| Err("the system doesn't answer".to_owned()))
}

type Told = mpsc::Receiver<Result<(), String>>;

#[cfg(windows)]
mod system {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    };

    /// For as long as the user takes.
    pub fn wait(told: &super::Told) -> Option<Result<(), String>> {
        told.recv().ok()
    }

    pub fn show(title: &str, text: &str) -> Result<(), String> {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (title, text) = (wide(title), wide(text));
        let looks = MB_OK | MB_ICONERROR | MB_SETFOREGROUND;
        // SAFETY: both texts end with a zero and are there until it returns. It needs no
        // window to belong to.
        let pressed =
            unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), looks) };
        if pressed == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::time::Duration;

    use dbus::arg::{PropMap, Variant};
    use dbus::blocking::Connection;

    const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
    /// How long the desktop has to take it.
    const ANSWERS_IN: Duration = Duration::from_secs(3);

    pub fn wait(told: &super::Told) -> Option<Result<(), String>> {
        // The connection has no limit of its own.
        told.recv_timeout(ANSWERS_IN + Duration::from_secs(1)).ok()
    }

    /// As a notification, which a desktop has without a toolkit of the app's.
    pub fn show(title: &str, text: &str) -> Result<(), String> {
        notify(title, &escaped(text)).map_err(|error| error.to_string())
    }

    fn notify(title: &str, text: &str) -> Result<(), dbus::Error> {
        let bus = Connection::new_session()?;
        let desktop = bus.with_proxy(NOTIFICATIONS, "/org/freedesktop/Notifications", ANSWERS_IN);
        // It stays until the user puts it away: critical, and without a time limit.
        let mut hints = PropMap::new();
        hints.insert("urgency".to_owned(), Variant(Box::new(2_u8)));
        let actions: Vec<&str> = Vec::new();
        let asks = (
            "Fleetify", 0_u32, "fleetify", title, text, actions, hints, 0_i32,
        );
        let (_id,): (u32,) = desktop.method_call(NOTIFICATIONS, "Notify", asks)?;
        Ok(())
    }

    /// The desktop reads some HTML in it.
    fn escaped(text: &str) -> String {
        let text = text.replace('&', "&amp;");
        text.replace('<', "&lt;").replace('>', "&gt;")
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    pub fn wait(told: &super::Told) -> Option<Result<(), String>> {
        told.recv().ok()
    }

    pub fn show(_: &str, _: &str) -> Result<(), String> {
        Err("there is no message without a window here".to_owned())
    }
}
