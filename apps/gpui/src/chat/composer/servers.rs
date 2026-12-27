//! The servers whose tools the agent gets (`remote/servers-chip.tsx`): a button
//! before "+", for those who have servers, with a menu over the composer.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::remote::attached::{Change, Offer, Shown, APPLIES_NEXT};
use fleetify_viewmodel::remote::run::no_tools;
use fleetify_viewmodel::settings::providers::{Standing, Tone};
use gpui::{
    deferred, div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, Context, Div,
    Font, FontWeight, Hsla, MouseButton, MouseDownEvent, SharedString, Stateful, Window,
};

use super::menus::Menu;
use super::{noted, Composer, Open};
use crate::assets::Icon;
use crate::settings::parts::line;
use crate::settings::providers::kit::{color_of, dot_drawing};
use crate::settings::remote::kit::error_color;
use crate::settings::Tab;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, lettered, paragraph, width_of};
use crate::ui::tooltip::titled;

const NAME: &str = "Servers";
const WIDTH: f32 = 280.0;
const COMES: Duration = Duration::from_millis(140);
const QUICK: Duration = Duration::from_millis(120);

/// What goes on in the menu.
#[derive(Default)]
pub(super) struct Attaching {
    /// The servers to attach show.
    is_picking: bool,
    /// A change is being kept.
    is_busy: bool,
    /// What became of the last one: kept, or why not.
    last: Option<Result<(), SharedString>>,
}

impl Composer {
    /// What the session has of servers. None where there are none to have.
    fn servers(&self, cx: &App) -> Option<Offer> {
        if self.hub.is_some() {
            return None;
        }
        let state = self.state.read(cx);
        let known = state.remote.read(cx).known();
        let session = self.choices.session()?;
        let runs_on = session.remote_connection_id.as_deref();
        let runs_on = runs_on.filter(|_| session.exec_mode == "ssh");
        let offer = if self.choices.is_draft() {
            let had = state.draft().map_or(&[][..], |draft| draft.attached());
            Offer::of_draft(had, known, runs_on)
        } else {
            Offer::of_session(state.attached(&self.session), known, runs_on)
        };
        (!known.all().is_empty() || !offer.attached.is_empty()).then_some(offer)
    }

    fn refuses_servers(&self, cx: &App) -> Option<String> {
        let session = self.choices.session()?;
        no_tools(
            &session.tool,
            &session.exec_mode,
            self.state.read(cx).lineup(),
        )
    }

    /// Changes the servers of the session.
    pub(super) fn change_servers(&mut self, change: Change, cx: &mut Context<Self>) {
        if self.attaching.is_busy {
            return;
        }
        self.attaching.last = None;
        if self.choices.is_draft() {
            self.state.update(cx, |state, cx| {
                state.set_draft(|draft| draft.change_attached(change), cx);
            });
            self.attaching.last = Some(Ok(()));
            cx.notify();
            return;
        }
        self.attaching.is_busy = true;
        let kept = self.state.read(cx).remote.read(cx);
        let kept = kept.attach(&self.session, change);
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            let _ = this.update(cx, |this, cx| {
                this.attaching.is_busy = false;
                this.attaching.last = Some(match kept {
                    Ok(servers) => {
                        let id = this.session.clone();
                        this.state
                            .update(cx, |state, cx| state.put_attached(&id, servers, cx));
                        Ok(())
                    }
                    Err(why) => Err(why.into()),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn is_servers_open(&self) -> bool {
        matches!(self.open, Some(Open::Menu(Menu::Servers)))
    }

    /// How much of the row the button takes.
    pub(super) fn servers_width(&self, window: &Window, cx: &App) -> f32 {
        let Some(offer) = self.servers(cx) else {
            return 0.0;
        };
        let font = window.text_style().font();
        let of = |text: &str, size, weight| {
            let font = Font {
                weight,
                ..font.clone()
            };
            width_of(text, font, size, window)
        };
        let name = of(NAME, 12.0, FontWeight::MEDIUM) + 0.06 * NAME.len() as f32;
        let count = match offer.attached.len() {
            0 => 0.0,
            count => 5.0 + of(&count.to_string(), 10.5, FontWeight::SEMIBOLD),
        };
        // The icon and what is around them, and the gap to the next button.
        8.0 + 11.0 + 5.0 + name + count + 8.0 + 1.0 + 2.0
    }

    /// The button, for who has servers.
    pub(super) fn servers_button(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let offer = self.servers(cx)?;
        let refusal = self.refuses_servers(cx);
        let can_open = refusal.is_none();
        let is_open = can_open && self.is_servers_open();
        let title = refusal.unwrap_or_else(|| offer.title());
        let count = offer.attached.len();
        let button = window.with_id(NAME, |window| {
            let hover = Hover::of("hover", window, cx);
            let on = can_open && (is_open || hover.is_on(cx));
            let color = if on && !is_open {
                palette.high()
            } else {
                palette.low()
            };
            let color = faded("color", color, QUICK, window, cx);
            let wash = palette.fg(if on { 0.05 } else { 0.0 });
            let wash = faded("wash", wash, QUICK, window, cx);
            let button = pressable(NAME, NAME);
            let button = if is_open {
                button
            } else {
                titled(button, title)
            };
            button
                .flex_none()
                .gap(px(5.0))
                .mr(px(1.0))
                .py(px(3.0))
                .px(px(8.0))
                .rounded(px(5.0))
                .bg(wash)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(
                    div()
                        .text_color(palette.dim())
                        .child(icon(Icon::Server, 11.0)),
                )
                .child(label(NAME).spacing(0.005))
                .children((count > 0).then(|| {
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.dim())
                        .child(label(count.to_string()).tabular())
                }))
                .map(|button| {
                    if can_open {
                        button.on_click(cx.listener(|this, _, _, cx| {
                            this.attaching.is_picking = false;
                            this.toggle_menu(Menu::Servers, cx);
                        }))
                    } else {
                        button.cursor_default().opacity(0.5)
                    }
                })
        });
        Some(
            div()
                .relative()
                .flex_none()
                .children(is_open.then(|| noted(&self.opener)))
                .child(button),
        )
    }

    /// The menu, over the composer.
    pub(super) fn servers_menu(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_servers_open() || self.refuses_servers(cx).is_some() {
            return None;
        }
        let offer = self.servers(cx)?;
        let is_busy = self.attaching.is_busy;
        let head = div()
            .pt(px(5.0))
            .px(px(9.0))
            .pb(px(4.0))
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .child(label("Servers"));
        let chips: Vec<_> = offer
            .attached
            .iter()
            .map(|had| self.attached_chip(had, palette, window, cx))
            .collect();
        let chips = (!chips.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .pt(px(2.0))
                .px(px(6.0))
                .pb(px(6.0))
                .children(chips)
        });
        let plus = small(Icon::Plus, palette).into_any_element();
        let attach = item(
            "attach",
            "Attach server…",
            !is_busy,
            plus,
            palette,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            if !this.attaching.is_busy {
                this.attaching.is_picking = !this.attaching.is_picking;
                cx.notify();
            }
        }));
        let others = self.attaching.is_picking.then(|| {
            let rows: Vec<_> = offer
                .others
                .iter()
                .filter_map(|other| Some((other, offer.attach(&other.id)?)))
                .map(|(other, change)| {
                    let dot = standing_dot(other.standing.as_ref(), palette).into_any_element();
                    let id = SharedString::from(other.id.clone());
                    item(id, other.name.clone(), !is_busy, dot, palette, window, cx)
                        .child(div().flex_1())
                        .child(policy(other, palette))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.attaching.is_picking = false;
                            this.change_servers(change.clone(), cx);
                        }))
                })
                .collect();
            let gear = small(Icon::Settings, palette).into_any_element();
            let manage = item("manage", "Manage servers…", true, gear, palette, window, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_menu(cx);
                    this.state
                        .update(cx, |state, cx| state.open_settings(Tab::Remote, cx));
                }));
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .py(px(2.0))
                .pl(px(12.0))
                .children(rows)
                .child(manage)
        });
        let last = self.attaching.last.as_ref().map(|last| {
            let (says, color) = match last {
                Ok(()) => (APPLIES_NEXT.into(), palette.dim()),
                Err(why) => (why.clone(), error_color(palette)),
            };
            div()
                .pt(px(6.0))
                .px(px(9.0))
                .pb(px(5.0))
                .text_size(px(11.0))
                .line_height(px(11.0 * 1.45))
                .text_color(color)
                .child(paragraph(says).within(px(WIDTH - 28.0)))
        });
        let shadow = cast(gpui::black().opacity(0.42), [0.0, -8.0], 28.0, 0.0);
        let menu = lettered(div(), palette)
            .id("servers-menu")
            .absolute()
            .occlude()
            .left_0()
            .bottom(px(6.0))
            .w(px(WIDTH))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its own button closes it itself.
                if !this.opener.get().contains(&event.position) && this.is_servers_open() {
                    this.close_menu(cx);
                }
            }))
            .child(head)
            .children(chips)
            .child(attach)
            .children(others)
            .children(last);
        let comes = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
        let menu = menu.with_animation("in", comes, |menu, time| {
            menu.opacity(time).bottom(px(6.0 - 4.0 * (1.0 - time)))
        });
        // Over what a new session offers above its row, but under a dialog.
        Some(if self.state.read(cx).overlays.read(cx).is_busy() {
            menu.into_any_element()
        } else {
            deferred(menu).with_priority(1).into_any_element()
        })
    }

    /// An attached server, with what takes it away again.
    fn attached_chip(
        &self,
        had: &Shown,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = format!("Detach {}", had.name);
        let change = Change::Detach(had.id.clone());
        let id = SharedString::from(format!("detach {}", had.id));
        let detach = window.with_id(id.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let color = if hover.is_on(cx) && !self.attaching.is_busy {
                palette.high()
            } else {
                palette.dim()
            };
            titled(pressable(id, title.clone()), title)
                .flex_none()
                .p(px(2.0))
                .rounded(px(3.0))
                .text_color(color)
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(
                    cx.listener(move |this, _, _, cx| this.change_servers(change.clone(), cx)),
                )
                .child(icon(Icon::X, 10.0))
        });
        let chip = div()
            .id(SharedString::from(format!("attached {}", had.id)))
            .flex()
            .items_center()
            .gap(px(5.0))
            .max_w_full()
            .py(px(2.0))
            .pl(px(7.0))
            .pr(px(3.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(11.5))
            .text_color(palette.high())
            .child(standing_dot(had.standing.as_ref(), palette))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(had.name.clone()).cut()),
            )
            .child(policy(had, palette))
            .child(detach);
        match &had.folder {
            Some(folder) => titled(chip, folder.clone()).into_any_element(),
            None => chip.into_any_element(),
        }
    }
}

/// How a connection stands, in a dot.
fn standing_dot(standing: Option<&Standing>, palette: Palette) -> Div {
    dot(
        standing.map_or(Tone::Idle, |standing| standing.tone),
        palette,
    )
}

pub(in crate::chat) fn dot(tone: Tone, palette: Palette) -> Div {
    div().flex().flex_none().child(
        dot_drawing()
            .size(px(6.0))
            .text_color(color_of(tone, palette)),
    )
}

fn small(which: Icon, palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .text_color(palette.dim())
        .child(icon(which, 11.0))
}

fn policy(of: &Shown, palette: Palette) -> Div {
    div()
        .flex_none()
        .text_size(px(10.5))
        .font_weight(FontWeight::NORMAL)
        .text_color(palette.dim())
        .child(label(of.policy.clone()))
}

fn item(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    is_enabled: bool,
    mark: AnyElement,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (id, name): (SharedString, SharedString) = (id.into(), name.into());
    let hover = window.with_id(id.clone(), |window| Hover::of("hover", window, cx));
    let fill = if is_enabled && hover.is_on(cx) {
        palette.srf()
    } else {
        Hsla::transparent_black()
    };
    pressable(id, name.clone())
        .w_full()
        .gap(px(8.0))
        .py(px(5.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .bg(fill)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .on_hover(hover.listen())
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .when(!is_enabled, |item| item.cursor_default().opacity(0.6))
        .child(mark)
        .child(div().min_w_0().child(label(name).cut()))
}
