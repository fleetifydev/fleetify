//! What can be done with a server besides connecting to it
//! (`settings/remote/connection-menu.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, relative, App, Bounds, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, KeyDownEvent, Pixels, Role, Window,
};

use super::kit::FADES;
use crate::assets::Icon;
use crate::settings::parts::{accent_ring, filled, line, RED};
use crate::shell::Cancel;
use crate::theme::{cast, hsla, palette};
use crate::ui::button::{faded, is_ringed, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Edit,
    Probe,
    Terminal,
    Remove,
}

impl Pick {
    const ALL: [Self; 4] = [Self::Edit, Self::Probe, Self::Terminal, Self::Remove];

    fn look(self) -> (&'static str, Icon) {
        match self {
            Self::Edit => ("Edit", Icon::Pencil),
            Self::Probe => ("Probe again", Icon::RefreshCw),
            Self::Terminal => ("Open terminal", Icon::SquareTerminal),
            Self::Remove => ("Remove", Icon::Trash2),
        }
    }
}

type Run = Rc<dyn Fn(Pick, &mut Window, &mut App)>;

/// The menu under a server's button, which is `at`.
pub struct ServerMenu {
    items: [(Pick, FocusHandle); 4],
    at: Rc<Cell<Bounds<Pixels>>>,
    run: Run,
}

impl ServerMenu {
    pub fn new(
        at: Rc<Cell<Bounds<Pixels>>>,
        run: impl Fn(Pick, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            items: Pick::ALL.map(|pick| (pick, cx.focus_handle().tab_stop(true))),
            at,
            run: Rc::new(run),
        }
    }

    /// Up and down go round.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.items.len();
        let mut items = self.items.iter();
        let at = items.position(|(_, focus)| focus.is_focused(window));
        let to = match (&*event.keystroke.key, at) {
            ("down", at) => at.map_or(0, |at| (at + 1) % count),
            ("up", at) => at.map_or(count - 1, |at| (at + count - 1) % count),
            _ => return,
        };
        cx.stop_propagation();
        self.items[to].1.focus(window, cx);
        cx.notify();
    }
}

impl EventEmitter<DismissEvent> for ServerMenu {}

impl Focusable for ServerMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.items[0].1.clone()
    }
}

impl Render for ServerMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const RADIUS: f32 = 8.0;
        let palette = palette(window, cx);
        let at = self.at.get();
        let items = self.items.each_ref().map(|(pick, focus)| {
            let (pick, (name, shown)) = (*pick, pick.look());
            window.with_id(name, |window| {
                let hover = Hover::of("hover", window, cx);
                let is_on = hover.is_on(cx);
                let red: Hsla = gpui::rgb(RED).into();
                let (text, fill) = if pick == Pick::Remove {
                    (red, red.opacity(0.10))
                } else {
                    (palette.high(), filled(palette))
                };
                let text = if is_on { text } else { palette.dim() };
                let fill = if is_on { fill } else { fill.opacity(0.0) };
                let text = faded("text", text, FADES, window, cx);
                let fill = faded("fill", fill, FADES, window, cx);
                let ring = accent_ring(is_ringed(focus, window, cx), RADIUS, 1.0, palette);
                let run = self.run.clone();
                pressable(name, name)
                    .role(Role::MenuItem)
                    .track_focus(focus)
                    .relative()
                    .w_full()
                    .gap(px(8.0))
                    .py(px(6.0))
                    .px(px(9.0))
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .bg(fill)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text)
                    .on_hover(hover.listen())
                    .child(icon(shown, 13.0))
                    .child(label(name))
                    .children(ring)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        cx.emit(DismissEvent);
                        // After the menu gave the keyboard back.
                        let run = run.clone();
                        window.defer(cx, move |window, cx| run(pick, window, cx));
                    }))
            })
        });
        let shadow = |alpha, down, blur| {
            let color = gpui::black().opacity(alpha);
            cast(color, [0.0, down], blur, 0.0)
        };
        let place = self.at.clone();
        div()
            .id("actions")
            .role(Role::Menu)
            .occlude()
            .absolute()
            .top(at.bottom() + px(4.0))
            .right(relative(1.0 - at.right() / window.viewport_size().width))
            .min_w(px(168.0))
            .p(px(4.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .shadow(vec![shadow(0.28, 10.0, 30.0), shadow(0.16, 2.0, 6.0)])
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !place.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(items)
    }
}
