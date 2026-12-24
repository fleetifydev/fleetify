//! Scrolling that eases to where the wheel sends it (Lenis, in the React UI).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    div, point, prelude::*, px, App, Div, ElementId, Pixels, ScrollHandle, Stateful, Window,
};

/// How fast the rest of the way is made (`lerp: 0.09` at 60 frames a second).
const RATE: f32 = 0.09 * 60.0;
/// `wheelMultiplier`
const WHEEL: f32 = 0.9;
/// What a line of the wheel scrolls: a browser's 100 px for a notch of three.
const LINE: f32 = 100.0 / 3.0;
/// Closer than this is there.
const THERE: Pixels = px(0.5);

/// The scrolling of one area. Its view draws while it goes on.
#[derive(Clone, Default)]
pub struct SmoothScroll {
    handle: ScrollHandle,
    way: Rc<Cell<Option<Way>>>,
}

#[derive(Clone, Copy)]
struct Way {
    to: Pixels,
    since: Instant,
}

impl SmoothScroll {
    /// The area, to put the content in.
    pub fn area(&self, id: impl Into<ElementId>, window: &mut Window, cx: &App) -> Stateful<Div> {
        self.go_on(window, cx);
        let scroll = self.clone();
        let view = window.current_view();
        div()
            .id(id)
            .overflow_hidden()
            .track_scroll(&self.handle)
            .on_scroll(move |event, _, cx| {
                let wheel = event.delta.pixel_delta(px(LINE)).y * WHEEL;
                if wheel == px(0.0) {
                    return;
                }
                let now = scroll.handle.offset().y;
                let way = scroll.way.get();
                let from = way.map_or(now, |way| way.to);
                let to = (from + wheel).clamp(-scroll.handle.max_offset().y, px(0.0));
                // What is around the area scrolls on from its edge.
                if to == now && way.is_none() {
                    return;
                }
                let since = way.map_or_else(Instant::now, |way| way.since);
                scroll.way.set(Some(Way { to, since }));
                cx.stop_propagation();
                cx.notify(view);
            })
    }

    fn go_on(&self, window: &mut Window, cx: &App) {
        let Some(way) = self.way.get() else { return };
        let at = self.handle.offset();
        // The list may have become shorter meanwhile.
        let to = way.to.max(-self.handle.max_offset().y);
        if cx.reduce_motion() || (to - at.y).abs() < THERE {
            self.handle.set_offset(point(at.x, to));
            self.way.set(None);
            return;
        }
        let now = Instant::now();
        let passed = (now - way.since).as_secs_f32().min(0.1);
        let part = 1.0 - (-RATE * passed).exp();
        self.handle
            .set_offset(point(at.x, at.y + (to - at.y) * part));
        self.way.set(Some(Way { to, since: now }));
        window.request_animation_frame();
    }
}
