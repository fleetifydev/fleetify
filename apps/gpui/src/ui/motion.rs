//! Hovers and changes that take a moment.

use std::time::Duration;

use fleetify_tokens::CubicBezier;
use gpui::{App, ElementId, Entity, Window};
use gpui_base::motion::Transition;

use crate::theme::curve;

/// A CSS `transition` of this duration and curve.
pub fn over(duration: Duration, along: CubicBezier) -> Transition {
    Transition::new(duration).ease(curve(along))
}

/// Whether the pointer is on an element, for what a hover changes over time or
/// in another element. Give the element [`listen`](Self::listen).
#[derive(Clone)]
pub struct Hover(Entity<bool>);

impl Hover {
    /// The hover kept under `id`, which is unique within the element around it.
    pub fn of(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        Self(window.use_keyed_state(id, cx, |_, _| false))
    }

    pub fn is_on(&self, cx: &App) -> bool {
        *self.0.read(cx)
    }

    /// What to pass to `on_hover`.
    pub fn listen(&self) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let hover = self.0.clone();
        move |on, _, cx| {
            hover.update(cx, |hover, cx| {
                if *hover != *on {
                    *hover = *on;
                    cx.notify();
                }
            });
        }
    }
}
