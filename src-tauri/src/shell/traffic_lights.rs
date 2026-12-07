//! Where the macOS window buttons (close, minimize, zoom) sit.
//!
//! The main window's title bar is an overlay, so the buttons float over the
//! renderer at the window's top left. Their close button's centre goes to
//! [`PLACE`]: 22 pt in from the window's top and left, on the centre line of
//! the 44 pt title row that the sidebar's top row (hide sidebar, back /
//! forward, Map / Chat) and the page headers share. The sidebar runs flush to
//! the window's edges, so the buttons sit as far in from its top as from its
//! left, as in Finder.
//!
//! Not tao's `traffic_light_position`: tao moves the buttons only while its
//! own content view draws, which under the webview it doesn't, so they stayed
//! in AppKit's corner. AppKit also lays its title bar out again, on a resize
//! for one, so each frame change of the buttons or of the views that hold
//! them puts them back.

/// The close button's centre, in points from the window's top-left corner.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
}

/// On the title row's centre line, as far in from the left as from the top.
#[cfg(target_os = "macos")]
pub const PLACE: Place = Place { x: 22.0, y: 22.0 };

/// Places the buttons again. Main thread.
#[cfg(target_os = "macos")]
pub fn reapply(window: &tauri::Window) {
    if let Ok(ns_window) = window.ns_window() {
        mac::apply(ns_window);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Place, PLACE as ROW};
    use block2::RcBlock;
    use objc2::rc::{Retained, Weak};
    use objc2_app_kit::{
        NSView, NSViewFrameDidChangeNotification, NSWindow, NSWindowButton, NSWindowStyleMask,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::ptr::NonNull;

    // AppKit's views live on the main thread, and so does all of this.
    thread_local! {
        static PLACE: Cell<Place> = const { Cell::new(ROW) };
        /// AppKit's own step from one button's left edge to the next, read
        /// before the first move.
        static PITCH: Cell<Option<f64>> = const { Cell::new(None) };
        /// The close button the frame observers watch. AppKit can build its
        /// title bar anew (full screen does), and new views are watched too.
        static WATCHED: Cell<usize> = const { Cell::new(0) };
    }

    /// `ns_window` is tauri's pointer to the live NSWindow.
    pub fn apply(ns_window: *mut c_void) {
        // SAFETY: the window's own NSWindow, used on the main thread.
        if let Some(window) = unsafe { Retained::retain(ns_window.cast::<NSWindow>()) } {
            place_buttons(&window);
        }
    }

    fn place_buttons(window: &Retained<NSWindow>) {
        // In full screen the buttons are in the strip AppKit slides down
        // from the top, where they stay.
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }
        let button = |kind| window.standardWindowButton(kind);
        let (Some(close), Some(mini), Some(zoom)) = (
            button(NSWindowButton::CloseButton),
            button(NSWindowButton::MiniaturizeButton),
            button(NSWindowButton::ZoomButton),
        ) else {
            return;
        };
        // SAFETY: superview hands back a retained view.
        let Some(bar) = (unsafe { close.superview() }) else {
            return;
        };
        // SAFETY: as above.
        let Some(container) = (unsafe { bar.superview() }) else {
            return;
        };
        watch(window, &close, [&close, &bar, &container]);

        let size = close.frame().size;
        let pitch = PITCH.get().unwrap_or_else(|| {
            let pitch = mini.frame().origin.x - close.frame().origin.x;
            PITCH.set(Some(pitch));
            pitch
        });
        let place = PLACE.get();

        // The title bar reaches down to the buttons' bottom edge and no
        // further (about AppKit's own 32 pt), so no more of the page under it
        // is title bar than before.
        let height = place.y + size.height / 2.0;
        let top = window.frame().size.height - height;
        let mut frame = container.frame();
        if frame.size.height != height || frame.origin.y != top {
            frame.size.height = height;
            frame.origin.y = top;
            container.setFrame(frame);
        }
        // The buttons sit on the title bar's bottom edge, wherever its y
        // axis starts.
        let y = if bar.isFlipped() {
            height - size.height
        } else {
            0.0
        };
        for (i, button) in [&close, &mini, &zoom].into_iter().enumerate() {
            let x = place.x - size.width / 2.0 + i as f64 * pitch;
            let mut origin = button.frame().origin;
            if (origin.x - x).abs() > 0.01 || (origin.y - y).abs() > 0.01 {
                origin.x = x;
                origin.y = y;
                button.setFrameOrigin(origin);
            }
        }
    }

    /// Places the buttons again whenever one of `views` changes its frame.
    fn watch(window: &Retained<NSWindow>, close: &NSView, views: [&NSView; 3]) {
        let key = close as *const NSView as usize;
        if WATCHED.get() == key {
            return;
        }
        WATCHED.set(key);
        let center = NSNotificationCenter::defaultCenter();
        for view in views {
            view.setPostsFrameChangedNotifications(true);
            let weak = Weak::from_retained(window);
            let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                if let Some(window) = weak.load() {
                    place_buttons(&window);
                }
            });
            // SAFETY: with no queue the block runs where the notification
            // is posted, and AppKit changes view frames on the main thread.
            // The center keeps the observer.
            unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(NSViewFrameDidChangeNotification),
                    Some(view.as_ref()),
                    None,
                    &block,
                );
            }
        }
    }
}
