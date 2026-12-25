//! Moving the window by the screens before the app, which have no title bar.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{prelude::*, Div, MouseButton, Stateful, WindowControlArea};

/// Whether the mouse went down beside what can be pressed: a move drags the
/// window then.
#[derive(Default)]
pub struct Drag(Rc<Cell<bool>>);

impl Drag {
    /// Has the window move with `screen`. What can be pressed on it occludes it.
    pub fn by(&self, screen: Stateful<Div>) -> Stateful<Div> {
        let is_held = || self.0.clone();
        let (down, moved) = (is_held(), is_held());
        let (up, up_out) = (is_held(), is_held());
        screen
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                down.set(!window.default_prevented());
            })
            .on_mouse_move(move |_, window, _| {
                if moved.take() {
                    window.start_window_move();
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| up.set(false))
            .on_mouse_up_out(MouseButton::Left, move |_, _, _| up_out.set(false))
    }
}
