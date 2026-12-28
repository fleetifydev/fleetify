//! What is after the field: the button to attach something, the one with the
//! rest, and the one that sends, queues or stops.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::brands::{troubles, ServerTrouble};
use fleetify_viewmodel::chat::composer::{Does, Moment};
use fleetify_viewmodel::chat::dictation::Mic;
use fleetify_viewmodel::chat::turns::{Reads, Style, View};
use gpui::{
    deferred, div, linear_color_stop, linear_gradient, prelude::*, px, rgb, Animation,
    AnimationExt as _, AnyElement, App, BoxShadow, Context, Div, Hsla, MouseButton, MouseDownEvent,
    SharedString, Stateful, Window,
};

use super::{noted, Composer, Enhanced, Open};
use crate::assets::Icon;
use crate::chat::panel::sign_of;
use crate::settings::Tab;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable, soft_ring};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::segments::{segments, Segment};
use crate::ui::text::{label, lettered};
use crate::ui::tooltip::{titled, titled_by};

/// The button at the end of the row.
pub(super) const PRIMARY: &str = "primary";
const WIDTH: f32 = 300.0;
const COMES: Duration = Duration::from_millis(180);
const FADES: Duration = Duration::from_millis(150);
const SWAPS: Duration = Duration::from_millis(220);
const RED: u32 = 0xf0_6e_6e;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Attach,
    More,
    Microphones,
    /// What Fleet does with a message.
    Fleet,
    /// The servers whose tools the agent gets.
    Servers,
    /// What the agent's commands can reach, and the rules for its tools.
    Sandbox,
    Tools,
    /// The session's branch, or the one it comes from.
    Branches,
    /// The open pull requests, and the checks of the one that shows.
    Pulls,
    Checks,
    /// Whether this one is to be merged.
    Merging(u64),
    /// Whether one is to be made, and how else that can be done.
    Making,
    MoreMaking,
}

impl Composer {
    pub(super) fn tools(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sandbox = self.sandbox_button(palette, window, cx);
        let tools = self.tools_button(palette, window, cx);
        let servers = self.servers_button(palette, window, cx);
        let attach = self.tool(Menu::Attach, palette, window, cx);
        let more = self.tool(Menu::More, palette, window, cx);
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(2.0))
            .children(sandbox)
            .children(tools)
            .children(servers)
            .child(attach)
            .child(more)
    }

    /// A button with its menu over it.
    fn tool(
        &self,
        which: Menu,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.tool_as(which, Quiet::USUAL, palette, window, cx)
            .mb(px(2.0))
    }

    /// The same as it looks under the map.
    pub(super) fn hub_tool(
        &self,
        which: Menu,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = Quiet {
            size: 26.0,
            radius: 7.0,
            icon: 15.0,
            rest: palette.low(),
        };
        self.tool_as(which, |_| look, palette, window, cx)
    }

    fn tool_as(
        &self,
        which: Menu,
        look: impl Fn(Palette) -> Quiet,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (title, shown) = match which {
            Menu::Attach if self.hub.is_some() => ("Attach or start from a source", Icon::Plus),
            Menu::Attach => ("Attach, mention a file, run a command", Icon::Plus),
            _ => ("More actions", Icon::Ellipsis),
        };
        let look = look(palette);
        let is_open = matches!(&self.open, Some(Open::Menu(open)) if *open == which);
        let menu = is_open.then(|| match which {
            Menu::Attach => self.attach_menu(palette, cx),
            _ => self.more_menu(palette, window, cx),
        });
        let button = quiet(title, shown, is_open, look, palette, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(which, cx)));
        // One of the MCP servers needs the user.
        let troubles = if which == Menu::More {
            self.troubles(cx)
        } else {
            Vec::new()
        };
        let dot = (!troubles.is_empty()).then(|| {
            div()
                .absolute()
                .top(px(5.0))
                .right(px(5.0))
                .size(px(7.0))
                .rounded_full()
                .border_1()
                .border_color(hsla(palette.theme.color.surface.sidebar))
                .bg(trouble_color(troubles.iter().any(|one| one.has_failed)))
        });
        div()
            .relative()
            .flex_none()
            .children(is_open.then(|| noted(&self.opener)))
            .child(button)
            .children(dot)
            .children(menu)
    }

    /// The MCP servers that failed, or wait for the user to sign in.
    fn troubles(&self, cx: &App) -> Vec<ServerTrouble> {
        troubles(self.state.read(cx).mcp.read(cx).known().all())
    }

    /// One of them, which leads to the settings.
    fn trouble_row(
        &self,
        trouble: ServerTrouble,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mark = div()
            .relative()
            .flex()
            .flex_none()
            .justify_center()
            .w(px(12.0))
            .children(sign_of(&trouble.mark, 14.0, palette))
            .child(
                div()
                    .absolute()
                    .right(px(-3.0))
                    .bottom(px(-2.0))
                    .size(px(6.0))
                    .rounded_full()
                    .bg(trouble_color(trouble.has_failed)),
            );
        let id = SharedString::from(format!("trouble {}", trouble.name));
        let row = pressable(id, trouble.says.clone())
            .w_full()
            .min_h(px(30.0))
            .gap(px(8.0))
            .px(px(9.0))
            .rounded(px(7.0))
            .text_size(px(sizes::S12_5))
            .text_color(palette.med())
            .hover(|row| row.bg(palette.fg(0.05)).text_color(palette.high()))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(mark)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(trouble.says).cut()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(sizes::S11_5))
                    .text_color(palette.dim())
                    .child(label(trouble.act)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_menu(cx);
                this.state
                    .update(cx, |state, cx| state.open_settings(Tab::Tools, cx));
            }));
        titled(row, trouble.hint).into_any_element()
    }

    pub(super) fn toggle_menu(&mut self, which: Menu, cx: &mut Context<Self>) {
        let is_open = matches!(&self.open, Some(Open::Menu(open)) if *open == which);
        self.open = (!is_open).then_some(Open::Menu(which));
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
    }

    pub(super) fn menu(
        &self,
        id: &'static str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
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
        let has_files = has_folder && self.hub.is_none();
        let mention = (has_files && can_write).then(|| {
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
            .children(command)
            .children(self.sources(palette, cx));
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
        let reads = self.state.read(cx).reads();
        let mut choice = |name: &'static str, options: &[(Reads, &'static str)]| {
            let (state, all) = (self.state.clone(), options.to_vec());
            let options = options
                .iter()
                .map(|(to, name)| Segment::new(*name, *name, *to == reads));
            let picks = segments(
                name,
                options.collect(),
                room + 4.0,
                palette,
                window,
                cx,
                move |picked, _, _, cx| {
                    let to = all.iter().find(|(_, name)| **name == **picked);
                    if let Some((to, _)) = to {
                        state.update(cx, |state, cx| state.set_reads(*to, cx));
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
            (View::Normal, "Normal"),
            (View::Thinking, "Thinking"),
            (View::Verbose, "Verbose"),
            (View::Summary, "Summary"),
        ];
        let views = views.map(|(view, name)| (Reads { view, ..reads }, name));
        let view = choice("Transcript view", &views);
        let styles = [
            (Style::Reading, "Reading"),
            (Style::Clean, "Clean"),
            (Style::Focused, "Focused"),
        ];
        let styles = styles.map(|(style, name)| (Reads { style, ..reads }, name));
        let style = choice("Chat style", &styles);
        let troubles = self.troubles(cx).into_iter();
        let troubles: Vec<_> = troubles
            .map(|trouble| self.trouble_row(trouble, palette, cx))
            .collect();
        let line = (!troubles.is_empty()).then(|| {
            div()
                .h(px(1.0))
                .my(px(3.0))
                .mx(px(8.0))
                .bg(hsla(palette.theme.color.border.subtle))
        });
        let menu = self
            .menu("more-menu", palette, cx)
            .right_0()
            .children(troubles)
            .children(line)
            .children(enhance)
            .child(view)
            .child(style);
        rising(menu, palette)
    }

    /// What the button at the end of the row does now.
    pub(super) fn does(&self) -> Does {
        let runs = self.seen.turn.running;
        let is_locked = self.is_locked();
        let answering = self.answering.as_ref();
        // What is for an agent doesn't wait for Fleet.
        let waits = !self.has_target() || is_locked || answering.is_some();
        Does::at(Moment {
            runs: runs && waits,
            is_locked,
            is_empty: self.is_empty(),
            answered: answering.map(|answering| answering.is_answered(&self.text)),
        })
    }

    fn primary_title(&self) -> SharedString {
        let does = self.does();
        if let Some(mic) = self.dictation.mic(does == Does::Listen) {
            return self.dictation.title(mic);
        }
        let title = match does {
            Does::Queue => "Queue (Enter): sends when this turn ends",
            Does::Stop => "Stop (Esc)",
            _ => "Send (Enter)",
        };
        title.into()
    }

    /// The button at the end of the row.
    pub(super) fn primary(
        &self,
        does: Does,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mic = self.dictation.mic(does == Does::Listen);
        // Without dictation it is Send, at rest.
        let is_idle = mic.is_none() && matches!(does, Does::Listen | Does::Nothing);
        let name = match (mic, does) {
            (Some(mic), _) => mic.name(),
            (_, Does::Queue) => "Queue",
            (_, Does::Stop) => "Stop",
            _ => "Send",
        };
        // Pressing it changes what it does while the pointer rests on it.
        let this = cx.entity();
        let title = move |cx: &App| this.read(cx).primary_title();
        let red: Hsla = gpui::rgb(RED).into();
        let quick = Duration::from_millis(180);
        window.with_id(PRIMARY, |window| {
            let hover = Hover::of("hover", window, cx);
            let on = hover.is_on(cx) && !is_idle;
            let stops = mic.is_none() && does == Does::Stop;
            // In the light theme the arrow stands on a dark key.
            let is_key = !palette.dark && mic.is_none() && matches!(does, Does::Send | Does::Queue);
            let (color, wash) = match (mic, on) {
                (Some(Mic::Listens), _) => (red, gpui::rgba(0xe8_54_54_1f).into()),
                (Some(Mic::Writes), _) => (palette.med(), palette.fg(0.0)),
                _ if is_key => (gpui::white(), palette.fg(0.0)),
                _ if stops && on => (red, red.opacity(0.08)),
                _ if stops => (palette.high(), red.opacity(0.0)),
                (_, true) => (palette.high(), palette.fg(0.07)),
                _ if is_idle || mic.is_some() => (palette.dim(), palette.fg(0.0)),
                (_, false) => (palette.high(), palette.fg(0.0)),
            };
            let color = faded("color", color, quick, window, cx);
            let wash = faded("wash", wash, quick, window, cx);
            let ring = stops.then(|| {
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
            let shown = match (mic, does) {
                (Some(Mic::Listens), _) => self.dictation.waves(),
                (Some(Mic::Writes), _) => loader(16.0, color).into_any_element(),
                (Some(Mic::Rests), _) => swapped(Icon::Mic, "mic"),
                (_, Does::Stop) => div()
                    .size(px(6.0))
                    .rounded(px(0.67))
                    .bg(color)
                    .into_any_element(),
                (_, Does::Queue) => swapped(Icon::Clock, "queue"),
                _ => swapped(Icon::ArrowUp, "send"),
            };
            let button = titled_by(pressable(PRIMARY, name), title);
            let button = soft_ring(button, 8.0, palette, window, cx)
                .justify_center()
                .flex_none()
                .size(px(28.0))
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
            button.on_click(cx.listener(move |this, _, window, cx| match (mic, does) {
                (Some(_), _) => this.dictate(window, cx),
                (_, Does::Stop) => this.chat.stop(),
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
            Enhanced::Says(says) => (icon(Icon::Sparkles, 10.0).stroke(1.75), says.clone()),
            Enhanced::Instead(_) => (icon(Icon::Undo, 10.0).stroke(2.0), "Undo enhance".into()),
            Enhanced::No | Enhanced::Underway => return None,
        };
        let can_undo = matches!(self.enhanced, Enhanced::Instead(_));
        let toast = pressable("enhanced", says.clone())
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
            .child(label(says.clone()))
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

/// How such a button looks.
#[derive(Clone, Copy)]
struct Quiet {
    size: f32,
    radius: f32,
    icon: f32,
    rest: Hsla,
}

impl Quiet {
    /// Beside the field.
    const USUAL: fn(Palette) -> Self = |palette| Self {
        size: 28.0,
        radius: 8.0,
        icon: 16.0,
        rest: palette.dim(),
    };
}

/// A button that is quiet until the pointer is on it, or its menu open.
fn quiet(
    title: &'static str,
    shown: Icon,
    is_open: bool,
    look: Quiet,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Composer>,
) -> Stateful<Div> {
    window.with_id(title, |window| {
        let hover = Hover::of("hover", window, cx);
        let on = is_open || hover.is_on(cx);
        let color = if on { palette.high() } else { look.rest };
        let color = faded("color", color, FADES, window, cx);
        let wash = palette.fg(if on { 0.07 } else { 0.0 });
        let wash = faded("wash", wash, FADES, window, cx);
        let button = pressable(title, title);
        let button = if is_open {
            button
        } else {
            titled(button, title)
        };
        soft_ring(button, look.radius, palette, window, cx)
            .justify_center()
            .size(px(look.size))
            .rounded(px(look.radius))
            .bg(wash)
            .text_color(color)
            .on_hover(hover.listen())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(icon(shown, look.icon).stroke(1.9))
    })
}

/// A row of the menus, with a key at its end.
/// How a server stands that needs the user.
fn trouble_color(has_failed: bool) -> gpui::Rgba {
    gpui::rgb(if has_failed { 0xe8_6e_6e } else { 0xd6_aa_5a })
}

pub(super) fn item(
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
pub(super) fn rising(menu: Stateful<Div>, palette: Palette) -> AnyElement {
    rising_over(menu, 34.0, palette)
}

/// The same, `over` the bottom of what it is in.
pub(super) fn rising_over(menu: Stateful<Div>, over: f32, palette: Palette) -> AnyElement {
    let rises = Animation::new(COMES).with_easing(curve(easing::GLIDE));
    let menu = lettered(menu, palette).with_animation("in", rises, move |menu, time| {
        menu.opacity(time).bottom(px(over - 5.0 * (1.0 - time)))
    });
    deferred(menu).into_any_element()
}
