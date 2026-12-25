//! Scrolling that eases to where the wheel sends it (Lenis, in the React UI).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    div, point, prelude::*, px, App, Bounds, Div, ElementId, Pixels, ScrollHandle, Stateful, Window,
};

use crate::theme::{hsla, Palette};

/// How fast the rest of the way is made (`lerp: 0.09` at 60 frames a second).
const RATE: f32 = 0.09 * 60.0;
/// `wheelMultiplier`
const WHEEL: f32 = 0.9;
/// What a line of the wheel scrolls: a browser's 100 px for a notch of three.
const LINE: f32 = 100.0 / 3.0;
/// How wide the thumb beside what scrolls is.
pub const THUMB: f32 = 4.0;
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

    /// The `area` with its thumb, which lies over the content and takes no room
    /// beside it. `name` is what no other area has.
    pub fn with_thumb(&self, name: &'static str, area: Stateful<Div>, palette: Palette) -> Div {
        let page = self.handle.bounds().size.height;
        let more = self.handle.max_offset().y;
        let above = -self.handle.offset().y;
        div()
            .relative()
            .group(name)
            .child(area.size_full())
            .children(thumb(name, page, more, above, palette))
    }

    /// Goes to where the middle of `part`, which is drawn there now, is in the
    /// middle of the area. The caller has its view drawn.
    pub fn centre(&self, part: Bounds<Pixels>) {
        let middle = self.handle.bounds().center().y;
        let to = self.handle.offset().y + middle - part.center().y;
        self.way.set(Some(Way {
            to: to.clamp(-self.handle.max_offset().y, px(0.0)),
            since: Instant::now(),
        }));
    }

    /// Has all of `part`, which is drawn there now, be in the area at once: as
    /// little further as that takes. False when it is already.
    pub fn reveal(&self, part: Bounds<Pixels>) -> bool {
        let area = self.handle.bounds();
        let by = if part.top() < area.top() {
            area.top() - part.top()
        } else if part.bottom() > area.bottom() {
            area.bottom() - part.bottom()
        } else {
            return false;
        };
        let at = self.handle.offset();
        let to = (at.y + by).clamp(-self.handle.max_offset().y, px(0.0));
        self.way.set(None);
        self.handle.set_offset(point(at.x, to));
        to != at.y
    }

    /// Goes back to the start at once.
    pub fn reset(&self) {
        self.way.set(None);
        self.handle.set_offset(point(px(0.0), px(0.0)));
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

/// The thumb beside a `page` that has `more` to show, of which some is `above`
/// it. It shows while the pointer is over the `group`.
pub fn thumb(
    group: &'static str,
    page: Pixels,
    more: Pixels,
    above: Pixels,
    palette: Palette,
) -> Option<Div> {
    if more <= px(0.0) || page <= px(0.0) {
        return None;
    }
    let whole = page + more;
    let height = (page * (page / whole)).max(px(18.0));
    let top = (page - height) * (above / more).clamp(0.0, 1.0);
    Some(
        div()
            .absolute()
            .right_0()
            .top(top)
            .w(px(THUMB))
            .h(height)
            .rounded(px(10.0))
            .invisible()
            .group_hover(group, |thumb| thumb.visible())
            .bg(hsla(palette.theme.color.border.strong)),
    )
}
