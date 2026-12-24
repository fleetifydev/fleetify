//! What is after the field: the button to attach something, the one with the
//! rest, and the one that sends, queues or stops.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use gpui::{
    deferred, div, linear_color_stop, linear_gradient, prelude::*, px, rgb, Animation,
    AnimationExt as _, AnyElement, BoxShadow, Context, Div, Hsla, MouseButton, MouseDownEvent,
    Stateful, Window,
};

use super::{noted, Composer, Enhanced, Open};
use crate::assets::Icon;
use crate::state::not_here_yet;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable, soft_ring};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::segments::{segments, Segment};
use crate::ui::text::{label, lettered};
use crate::ui::tooltip::titled;

const WIDTH: f32 = 300.0;
const COMES: Duration = Duration::from_millis(180);
const FADES: Duration = Duration::from_millis(150);
const SWAPS: Duration = Duration::from_millis(220);
const RED: u32 = 0xf0_6e_6e;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Attach,
    More,
}

/// What the last button does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    Send,
    Queue,
    Stop,
    /// There is nothing to send: it takes dictation.
    Listen,
}

impl Composer {
    pub(super) fn tools(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let attach = "Attach, mention a file, run a command";
        let attach = self.tool(Menu::Attach, attach, Icon::Plus, palette, window, cx);
        let more = self.tool(
            Menu::More,
            "More actions",
            Icon::Ellipsis,
            palette,
            window,
            cx,
        );
        div()
            .flex()
            .flex_none()
            .gap(px(2.0))
            .child(attach)
            .child(more)
    }

    /// A button with its menu over it.
    fn tool(
        &self,
        which: Menu,
        title: &'static str,
        shown: Icon,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_open = matches!(&self.open, Some(Open::Menu(open)) if *open == which);
        let menu = is_open.then(|| match which {
            Menu::Attach => self.attach_menu(palette, cx),
            Menu::More => self.more_menu(palette, window, cx),
        });
        let button = quiet(title, title, shown, is_open, palette, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(which, cx)));
        div()
            .relative()
            .flex_none()
            .mb(px(2.0))
            .children(is_open.then(|| noted(&self.opener)))
            .child(button)
            .children(menu)
    }

    fn toggle_menu(&mut self, which: Menu, cx: &mut Context<Self>) {
        let is_open = matches!(&self.open, Some(Open::Menu(open)) if *open == which);
        self.open = (!is_open).then_some(Open::Menu(which));
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
    }

    fn menu(&self, id: &'static str, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let shadow = cast(gpui::black().opacity(0.6), [0.0, 18.0], 44.0, -14.0);
        div()
            .id(id)
            .absolute()
            .occlude()
            .w(px(WIDTH))
            .p(px(5.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(palette.fg(0.1))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its own button closes it itself.
                if !this.opener.get().contains(&event.position) {
                    this.close_menu(cx);
                }
            }))
    }

    fn attach_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_folder = self
            .choices
            .session()
            .is_some_and(|session| !session.project_path.is_empty());
        let attach = item("Attach a file or image…", None, "", false, palette).on_click(
            cx.listener(|this, _, _, cx| {
                this.ask_for_files(cx);
                this.close_menu(cx);
            }),
        );
        let can_write = !self.is_locked();
        let mention = (has_folder && can_write).then(|| {
            item("Mention a file", None, "@", false, palette).on_click(cx.listener(
                |this, _, window, cx| {
                    this.close_menu(cx);
                    this.mention_file(window, cx);
                },
            ))
        });
        let command = can_write.then(|| {
            item("Run a command", None, "/", false, palette).on_click(cx.listener(
                |this, _, window, cx| {
                    this.close_menu(cx);
                    this.start_command(window, cx);
                },
            ))
        });
        let menu = self
            .menu("attach-menu", palette, cx)
            .left_0()
            .child(attach)
            .children(mention)
            .children(command);
        rising(menu, palette)
    }

    fn more_menu(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_underway = matches!(self.enhanced, Enhanced::Underway);
        let has_enhancer = self.state.read(cx).lineup().features.prompt_enhancer;
        let enhance = has_enhancer.then(|| {
            let name = if is_underway {
                "Enhancing…"
            } else {
                "Enhance prompt"
            };
            let is_off = !self.can_enhance() && !is_underway;
            let row = item(name, Some(Icon::Wand), "Ctrl+I", is_off, palette);
            let row = row.when(is_underway, |row| row.text_color(gpui::rgba(0x60_a5_fa_f2)));
            if self.choices.is_linked() {
                const LOCK: &str = "Enhance isn't available for a session from a terminal.";
                return titled(row, LOCK);
            }
            row.on_click(cx.listener(|this, _, _, cx| {
                this.enhance(cx);
                this.close_menu(cx);
            }))
        });
        let room = WIDTH - 2.0 - 10.0 - 12.0;
        let mut choice =
            |name: &'static str, options: &[(&'static str, &'static str)], on: &'static str| {
                let state = self.state.clone();
                let options = options
                    .iter()
                    .map(|(id, name)| Segment::new(*id, *name, *id == on));
                let picks = segments(
                    name,
                    options.collect(),
                    room + 4.0,
                    palette,
                    window,
                    cx,
                    move |id, _, window, cx| {
                        if **id != *on {
                            not_here_yet(&state, "This view of the chat", window, cx);
                        }
                    },
                );
                div()
                    .pt(px(6.0))
                    .px(px(6.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .mb(px(5.0))
                            .text_size(px(sizes::S11))
                            .text_color(palette.dim())
                            .child(label(name)),
                    )
                    .child(picks.mx(px(-2.0)))
            };
        let views = [
            ("normal", "Normal"),
            ("thinking", "Thinking"),
            ("verbose", "Verbose"),
            ("summary", "Summary"),
        ];
        let view = choice("Transcript view", &views, "normal");
        let styles = [
            ("reading", "Reading"),
            ("clean", "Clean"),
            ("focused", "Focused"),
        ];
        let style = choice("Chat style", &styles, "clean");
        let menu = self
            .menu("more-menu", palette, cx)
            .right_0()
            .children(enhance)
            .child(view)
            .child(style);
        rising(menu, palette)
    }

    /// The button at the end of the row.
    pub(super) fn primary(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let runs = self.seen.turn.running;
        let does = match &self.answering {
            Some(_) if runs => Does::Stop,
            Some(answering) if answering.is_answered(&self.text) => Does::Send,
            Some(_) => Does::Listen,
            None if runs && !self.is_empty() && !self.is_locked() => Does::Queue,
            None if runs => Does::Stop,
            None if !self.is_empty() && !self.is_locked() => Does::Send,
            None => Does::Listen,
        };
        let is_off = self.is_locked() || self.answering.is_some();
        // While it is off there is no dictation: it is Send, at rest.
        let is_idle = does == Does::Listen && is_off;
        let title = match does {
            Does::Queue => "Queue (Enter): sends when this turn ends",
            Does::Stop => "Stop (Esc)",
            Does::Send => "Send (Enter)",
            Does::Listen if is_idle => "Send (Enter)",
            Does::Listen => "Dictate: click to start, again to insert",
        };
        let name = match does {
            Does::Queue => "Queue",
            Does::Stop => "Stop",
            Does::Listen if !is_idle => "Dictate",
            _ => "Send",
        };
        let red: Hsla = gpui::rgb(RED).into();
        let quick = Duration::from_millis(180);
        window.with_id("primary", |window| {
            let hover = Hover::of("hover", window, cx);
            let on = hover.is_on(cx) && !is_idle;
            // In the light theme the arrow stands on a dark key.
            let is_key = !palette.dark && matches!(does, Does::Send | Does::Queue);
            let (color, wash) = match (does, on) {
                _ if is_key => (gpui::white(), palette.fg(0.0)),
                (Does::Stop, true) => (red, red.opacity(0.08)),
                (Does::Stop, false) => (palette.high(), red.opacity(0.0)),
                (Does::Listen, false) => (palette.dim(), palette.fg(0.0)),
                (Does::Listen, true) => (palette.high(), palette.fg(0.07)),
                (_, true) => (palette.high(), palette.fg(0.07)),
                (_, false) => (palette.high(), palette.fg(0.0)),
            };
            let color = faded("color", color, quick, window, cx);
            let wash = faded("wash", wash, quick, window, cx);
            let ring = (does == Does::Stop).then(|| {
                let line = if on {
                    red.opacity(0.45)
                } else {
                    palette.fg(0.18)
                };
                div()
                    .absolute()
                    .inset(px(4.0))
                    .rounded(px(10.0))
                    .border(px(1.5))
                    .border_color(line)
            });
            let shown = match does {
                Does::Stop => div()
                    .size(px(6.0))
                    .rounded(px(0.67))
                    .bg(color)
                    .into_any_element(),
                Does::Queue => swapped(Icon::Clock, "queue"),
                Does::Listen if !is_idle => swapped(Icon::Mic, "mic"),
                _ => swapped(Icon::ArrowUp, "send"),
            };
            let button = titled(pressable("primary", name), title)
                .relative()
                .justify_center()
                .flex_none()
                .size(px(28.0))
                .ml(px(4.0))
                .rounded(px(8.0))
                .bg(wash)
                .when(is_key, |button| key(button, on))
                .text_color(color)
                .on_hover(hover.listen())
                .children(ring)
                .child(shown)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
            if is_idle {
                return button.cursor_default();
            }
            button.on_click(cx.listener(move |this, _, window, cx| match does {
                Does::Listen => not_here_yet(&this.state, "Dictation", window, cx),
                Does::Stop => this.chat.stop(),
                _ => this.submit(window, cx),
            }))
        })
    }

    /// What became of the draft that was to be written better, under the field.
    pub(super) fn enhanced(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let (shown, says) = match &self.enhanced {
            Enhanced::Says(says) => (icon(Icon::Sparkles, 10.0).stroke(1.75), *says),
            Enhanced::Instead(_) => (icon(Icon::Undo, 10.0).stroke(2.0), "Undo enhance"),
            Enhanced::No | Enhanced::Underway => return None,
        };
        let can_undo = matches!(self.enhanced, Enhanced::Instead(_));
        let toast = pressable("enhanced", says)
            .absolute()
            .right(px(10.0))
            .bottom(px(-22.0))
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .bg(hsla(palette.theme.color.surface.active))
            .text_size(px(sizes::S10_5))
            .text_color(palette.med())
            .child(shown)
            .child(label(says))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .map(|toast| {
                if !can_undo {
                    return toast.cursor_default();
                }
                toast.on_click(cx.listener(|this, _, window, cx| this.undo_enhance(window, cx)))
            });
        let coming = Animation::new(FADES).with_easing(curve(easing::EASE_OUT));
        Some(toast.with_animation(says, coming, |toast, time| toast.opacity(time)))
    }
}

/// An icon that takes the place of the one before: it grows and turns in.
fn swapped(shown: Icon, id: &'static str) -> AnyElement {
    let swapping = Animation::new(SWAPS).with_easing(curve(easing::GLIDE));
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .with_animation(id, swapping, move |place, time| {
            let size = 16.0 * (0.6 + 0.4 * time);
            let turned = -20.0 * (1.0 - time);
            place
                .opacity(time)
                .child(icon(shown, size).stroke(1.9).turned(turned))
        })
        .into_any_element()
}

/// The dark key that sends, in the light theme.
fn key(button: Stateful<Div>, hovered: bool) -> Stateful<Div> {
    let (above, below) = if hovered {
        (0x2e_2e_30, 0x1d_1d_20)
    } else {
        (0x2c_2c_2e, 0x1c_1c_1e)
    };
    let edge = BoxShadow {
        inset: true,
        ..cast(gpui::white().opacity(0.14), [0.0, 1.0], 0.0, 0.0)
    };
    button
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgb(above), 0.0),
            linear_color_stop(rgb(below), 1.0),
        ))
        .shadow(vec![
            edge,
            cast(gpui::black().opacity(0.25), [0.0, 1.0], 2.0, 0.0),
        ])
}

/// A button that is quiet until the pointer is on it, or its menu open.
fn quiet(
    id: &'static str,
    title: &'static str,
    shown: Icon,
    is_open: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> Stateful<Div> {
    window.with_id(id, |window| {
        let hover = Hover::of("hover", window, cx);
        let on = is_open || hover.is_on(cx);
        let color = if on { palette.high() } else { palette.dim() };
        let color = faded("color", color, FADES, window, cx);
        let wash = palette.fg(if on { 0.07 } else { 0.0 });
        let wash = faded("wash", wash, FADES, window, cx);
        let button = pressable(id, title);
        let button = if is_open {
            button
        } else {
            titled(button, title)
        };
        soft_ring(button, 8.0, palette, window, cx)
            .justify_center()
            .size(px(28.0))
            .rounded(px(8.0))
            .bg(wash)
            .text_color(color)
            .on_hover(hover.listen())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(icon(shown, 16.0).stroke(1.9))
    })
}

/// A row of the menus, with a key at its end.
fn item(
    name: &'static str,
    shown: Option<Icon>,
    key: &'static str,
    is_off: bool,
    palette: Palette,
) -> Stateful<Div> {
    let shown = shown.map(|shown| {
        div()
            .flex_none()
            .text_color(palette.dim())
            .child(icon(shown, 12.0).stroke(1.75))
    });
    pressable(name, name)
        .w_full()
        .min_h(px(30.0))
        .gap(px(9.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .text_size(px(sizes::S12_5))
        .text_color(palette.med())
        .map(|item| {
            if is_off {
                return item.opacity(0.5).cursor_default();
            }
            item.hover(|item| item.bg(palette.fg(0.06)).text_color(palette.high()))
        })
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .children(shown)
        .child(div().flex_1().child(label(name)))
        .child(div().text_color(palette.dim()).child(label(key)))
}

/// Lets a menu come in over its button, and over the composer's own lines.
fn rising(menu: Stateful<Div>, palette: Palette) -> AnyElement {
    let rises = Animation::new(COMES).with_easing(curve(easing::GLIDE));
    let menu = lettered(menu, palette).with_animation("in", rises, |menu, time| {
        menu.opacity(time).bottom(px(34.0 - 5.0 * (1.0 - time)))
    });
    deferred(menu).into_any_element()
}
