//! What the plugins' pages and dialogs are made of.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, relative, svg, Animation, AnimationExt as _, App, Context, DismissEvent,
    Div, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, MouseButton,
    Pixels, Role, SharedString, Stateful, Task, Toggled, Window,
};
use gpui_base::input::{InputEvent, InputState};
use gpui_base::motion::transition;

use crate::assets::{mono, Icon};
use crate::overlays::{tell, Overlays};
use crate::settings::parts::{filled, line, small_text, Tone, Tones, GREEN, RED};
use crate::shell::Cancel;
use crate::state::{open_page, AppState};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::dialog::{coming_in, scrim};
use crate::ui::field::hinted;
use crate::ui::follow::Follower;
use crate::ui::icon::icon;
use crate::ui::mark::turning;
use crate::ui::motion::{over, Hover};
use crate::ui::page::page_width;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// `rgb(72 199 142)`, for what is new.
pub const FRESH: u32 = 0x48_c7_8e;
/// `#facc15`, for what the user should look at.
pub const CAUTION: u32 = 0xfa_cc_15;

/// How long what is under way takes to turn round once (`.spin`).
pub const TURNS: Duration = Duration::from_millis(900);
const QUICK: Duration = Duration::from_millis(80);
const FADES: Duration = Duration::from_millis(100);
const DIMS: Duration = Duration::from_millis(120);

/// `--sidebar`, on which the cards and the dialogs are.
pub fn surface(palette: Palette) -> Hsla {
    hsla(palette.theme.color.surface.sidebar)
}

/// `--card`, the page itself.
pub fn ground(palette: Palette) -> Hsla {
    hsla(palette.theme.color.surface.card)
}

/// `--sidebar-border`
pub fn edge(palette: Palette) -> Hsla {
    hsla(palette.theme.color.border.sidebar)
}

/// How a button looks, and how long it takes to look otherwise.
#[derive(Clone, Copy)]
pub struct Skin {
    pub tones: Tones,
    pub radius: f32,
    pub has_border: bool,
    pub fades: Duration,
}

impl Skin {
    /// Solid, and always the same.
    pub fn solid(radius: f32, palette: Palette) -> Self {
        Self::still(palette.high(), Some(ground(palette)), None, radius)
    }

    /// Solid, on the colour `under`, which shows through while the pointer is on
    /// it, and more so while it can't be pressed.
    pub fn glassy(fill: Hsla, text: Hsla, is_enabled: bool, under: Hsla) -> Self {
        let seen = |shown: f32| Tone {
            text: under.blend(text.opacity(shown)),
            fill: under.blend(fill.opacity(shown)),
            edge: gpui::transparent_black(),
        };
        let tones = if is_enabled {
            Tones {
                rest: seen(1.0),
                hovered: seen(0.88),
            }
        } else {
            Tones::steady(seen(0.55))
        };
        Self {
            tones,
            radius: 7.0,
            has_border: false,
            fades: DIMS,
        }
    }

    /// Words in the colour `text`, which fill in under the pointer.
    pub fn quiet(text: Hsla, has_border: bool, radius: f32, palette: Palette) -> Self {
        let edge = edge(palette);
        let rest = Tone {
            text,
            fill: palette.srf().opacity(0.0),
            edge,
        };
        let hovered = Tone {
            text: palette.high(),
            fill: palette.srf(),
            edge,
        };
        Self {
            tones: Tones { rest, hovered },
            radius,
            has_border,
            fades: QUICK,
        }
    }

    /// The same for one of a few, which stays filled while it `is_on`.
    pub fn choice(is_on: bool, has_border: bool, radius: f32, palette: Palette) -> Self {
        let quiet = Self::quiet(palette.med(), has_border, radius, palette);
        if !is_on {
            return quiet;
        }
        let tone = Tone {
            text: palette.high(),
            fill: filled(palette),
            edge: edge(palette),
        };
        Self {
            tones: Tones::steady(tone),
            ..quiet
        }
    }

    /// Always the same: `fill` with these words in it, or an outline.
    pub fn still(color: Hsla, text: Option<Hsla>, line: Option<Hsla>, radius: f32) -> Self {
        let clear = gpui::transparent_black();
        let tone = Tone {
            text: text.unwrap_or(color),
            fill: if text.is_some() { color } else { clear },
            edge: line.unwrap_or(clear),
        };
        Self {
            tones: Tones::steady(tone),
            radius,
            has_border: line.is_some(),
            fades: FADES,
        }
    }
}

/// A button that looks like `skin`. Tab passes it by unless it `is_enabled`.
/// `name` is what a screen reader says, and no other in the part around it has.
pub fn button(
    name: impl Into<SharedString>,
    skin: Skin,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = name.into();
    let id = ElementId::Name(name.clone());
    window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let tone = if is_enabled && hover.is_on(cx) {
            skin.tones.hovered
        } else {
            skin.tones.rest
        };
        let text = faded("text", tone.text, skin.fades, window, cx);
        let fill = faded("fill", tone.fill, skin.fades, window, cx);
        let edge = faded("edge", tone.edge, skin.fades, window, cx);
        let focus = own_focus("focus", window, cx).tab_stop(is_enabled);
        let border = if skin.has_border { 1.0 } else { 0.0 };
        let ring = own_ring(is_ringed(&focus, window, cx), skin.radius, border);
        pressable(id, name)
            .track_focus(&focus)
            .relative()
            .flex_none()
            .justify_center()
            .rounded(px(skin.radius))
            .when(skin.has_border, |button| {
                button.border_1().border_color(edge)
            })
            .bg(fill)
            .text_color(text)
            .on_hover(hover.listen())
            .children(ring)
            .when(!is_enabled, |button| button.cursor_default())
    })
}

/// A small button with a mark and nothing around it.
pub fn mark_button(
    title: impl Into<SharedString>,
    mark: Icon,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let title = title.into();
    let skin = Skin::still(color, None, None, 5.0);
    let button = button(title.clone(), skin, true, window, cx);
    titled(button, title).size(px(24.0)).child(icon(mark, 12.0))
}

/// The words of a button, this large.
pub fn words(
    button: Stateful<Div>,
    text: impl Into<SharedString>,
    size: f32,
    weight: FontWeight,
) -> Stateful<Div> {
    button
        .text_size(px(size))
        .font_weight(weight)
        .child(label(text))
}

/// `width: 30px; height: 18px`: whether something is in use. It can't be
/// pressed while it `is_busy`.
pub fn switch(
    name: &'static str,
    title: &'static str,
    is_on: bool,
    is_busy: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    const SLIDES: Duration = Duration::from_millis(180);
    const RADIUS: f32 = 9.0;
    let palette = palette(window, cx);
    window.with_id("switch", |window| {
        let slides = over(SLIDES, easing::STANDARD);
        let left = transition("left", if is_on { 13.0 } else { 1.0 }, slides, window, cx);
        let shown = if is_busy { 0.55 } else { 1.0 };
        let shown = transition("shown", shown, over(DIMS, easing::EASE), window, cx);
        let track = if is_on {
            gpui::rgb(GREEN).into()
        } else {
            filled(palette)
        };
        let track = faded("track", track, SLIDES, window, cx);
        let focus = own_focus("focus", window, cx).tab_stop(!is_busy);
        let ring = own_ring(is_ringed(&focus, window, cx), RADIUS, 1.0);
        let shadow = cast(gpui::black().opacity(0.25), [0.0, 1.0], 2.0, 0.0);
        titled(pressable("switch", name), title)
            .role(Role::Switch)
            .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
            .track_focus(&focus)
            .relative()
            .flex_none()
            .w(px(30.0))
            .h(px(18.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(line(palette))
            .bg(track)
            .opacity(shown)
            .child(
                div()
                    .absolute()
                    .top(px(1.0))
                    .left(px(left))
                    .size(px(14.0))
                    .rounded_full()
                    .bg(gpui::white())
                    .shadow(vec![shadow]),
            )
            .children(ring)
            .when(is_busy, |switch| switch.cursor_default())
    })
}

/// A surface with a list or a text on it.
pub fn card(palette: Palette) -> Div {
    div()
        .rounded(px(10.0))
        .border_1()
        .border_color(edge(palette))
        .bg(surface(palette))
}

/// What shows in place of a list with nothing in it.
pub fn hint(
    mark: Option<gpui::AnyElement>,
    text: impl Into<SharedString>,
    more: Option<&'static str>,
    palette: Palette,
) -> Div {
    const MORE: f32 = 380.0;
    let line = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(12.5))
        .children(mark)
        .child(label(text));
    let more = more.map(|more| {
        div()
            .max_w(px(MORE))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_center()
            .text_color(palette.ghost())
            .child(paragraph(more))
    });
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .py(px(60.0))
        .px(px(20.0))
        .text_color(palette.low())
        .child(line)
        .children(more)
}

/// The same while something is read.
pub fn loading(text: &'static str, palette: Palette) -> Div {
    let mark = turning(Icon::LoaderCircle, 12.0, palette.low(), TURNS).into_any_element();
    hint(Some(mark), text, None, palette)
}

/// What went wrong, in a box of its own.
pub fn wrong(why: impl Into<SharedString>, size: f32) -> Div {
    let red: Hsla = gpui::rgb(RED).into();
    small_text(why, red)
        .py(px(8.0))
        .px(px(12.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(red.opacity(0.35))
        .bg(red.opacity(0.10))
        .text_size(px(size))
}

/// The same without a box.
pub fn wrong_line(why: impl Into<SharedString>, size: f32) -> Div {
    small_text(why, gpui::rgb(RED).into()).text_size(px(size))
}

/// The words over a part, in capitals.
pub fn over_part(name: &str, size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(label(name.to_uppercase()).spacing(0.10))
}

/// The points of a list in letters of `size`, without a mark, as today's.
pub fn points(all: impl IntoIterator<Item = gpui::AnyElement>, [size, leading]: [f32; 2]) -> Div {
    div()
        .pl(px(18.0))
        .text_size(px(size))
        .line_height(relative(leading))
        .children(all.into_iter().map(|point| div().child(point)))
}

/// Words that lead to a page on the web, if `to` is one.
pub fn web_link(
    name: impl Into<SharedString>,
    to: String,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let skin = Skin::still(gpui::transparent_black(), None, None, 2.0);
    button(name, skin, true, window, cx)
        .role(Role::Link)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            open_page(&to, cx);
        })
}

/// How the box of a field looks.
#[derive(Clone, Copy)]
pub struct Boxed {
    pub y: f32,
    pub x: f32,
    pub radius: f32,
    pub size: f32,
    pub is_mono: bool,
    /// Whether its edge changes while it has the keyboard.
    pub is_lit: bool,
}

impl Boxed {
    /// Of a secret.
    pub const SECRET: Self = Self {
        y: 7.0,
        x: 11.0,
        radius: 6.0,
        size: 12.0,
        is_mono: true,
        is_lit: true,
    };

    pub fn show<V: 'static>(
        self,
        field: &Entity<InputState>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let focus = field.focus_handle(cx);
        let edge = if self.is_lit && focus.is_focused(window) {
            line(palette)
        } else {
            edge(palette)
        };
        window.with_id(("field", field.entity_id()), |window| {
            let edge = faded("edge", edge, FADES, window, cx);
            div()
                .id(("field", field.entity_id()))
                .min_w_0()
                .py(px(self.y))
                .px(px(self.x))
                .rounded(px(self.radius))
                .border_1()
                .border_color(edge)
                .bg(palette.srf())
                .text_size(px(self.size))
                .text_color(palette.high())
                .cursor_text()
                .when(self.is_mono, |field| field.font_family(mono(cx)))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // The room around the words is the field's too.
                    if !focus.is_focused(window) {
                        focus.focus(window, cx);
                    }
                })
                .child(hinted(field, palette.high().opacity(0.5), palette, cx))
        })
    }
}

/// Has the view drawn as something is typed in `field`, and Enter in it do what
/// `entered` does.
pub fn follow_field<V: 'static>(
    field: &Entity<InputState>,
    entered: fn(&mut V, &mut Window, &mut Context<V>),
    window: &mut Window,
    cx: &mut Context<V>,
) {
    cx.subscribe_in(
        field,
        window,
        move |this, _, event, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => entered(this, window, cx),
            _ => {}
        },
    )
    .detach();
}

/// A dialog of these pages.
pub trait Dialog: Sized + EventEmitter<DismissEvent> + 'static {
    /// Whether what it does goes on. It stays open for that long, to say what
    /// went wrong.
    fn is_busy(&self, cx: &App) -> bool;

    /// Whether something is written in it, which a press beside it must not
    /// throw away.
    fn is_filled(&self, _: &App) -> bool {
        false
    }

    /// What keeps the part in sight that has the keyboard.
    fn follower(&mut self) -> &mut Follower;

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// What it did is over, and failed if there is a reason.
    fn settle(&mut self, _why: Option<SharedString>) {}

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.is_busy(cx) {
            self.dismiss(cx);
        }
    }
}

/// What a dialog began, and waits for.
pub struct Begun<T> {
    /// What to say over the reason if it fails.
    pub fails: String,
    pub overlays: Entity<Overlays>,
    pub call: Task<Result<T, String>>,
}

impl<T: 'static> Begun<T> {
    /// Gives the answer to the dialog. If that has gone with its page by then,
    /// the user is told of a failure over the window, or of what is `left` to do.
    pub fn wait<V: Dialog>(
        self,
        left: impl FnOnce(T) -> Option<&'static str> + 'static,
        window: &Window,
        cx: &mut Context<V>,
        done: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let answer = self.call.await;
            let Some(this) = this.upgrade() else {
                let why = match answer {
                    Ok(answer) => left(answer).map(str::to_owned),
                    Err(why) => Some(why),
                };
                if let Some(why) = why {
                    tell(&self.overlays, self.fails, why, cx);
                }
                return;
            };
            this.update(cx, |this, cx| {
                let (answer, why) = match answer {
                    Ok(answer) => (Some(answer), None),
                    Err(why) => (None, Some(why.into())),
                };
                this.settle(why);
                if let Some(answer) = answer {
                    done(this, answer, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// The parts of a dialog, under each other.
#[derive(Default)]
pub struct Parts(Vec<gpui::AnyElement>);

impl ParentElement for Parts {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.0.extend(elements);
    }
}

/// How a dialog is laid out.
pub struct Frame {
    pub width: f32,
    pub gap: f32,
    /// Whether it is seen to come.
    pub comes_in: bool,
}

impl Frame {
    /// How wide what is in it is on this page.
    pub fn room(&self, state: &Entity<AppState>, window: &Window, cx: &App) -> Pixels {
        // Around the dialog, and in it, its edge included.
        const OUTSIDE: f32 = 40.0;
        const INSIDE: f32 = 46.0;
        let most = page_width(state, window, cx) - px(OUTSIDE);
        most.min(px(self.width)) - px(INSIDE)
    }
}

/// The whole of a dialog. It has the keyboard as `focus` until one of its parts
/// does.
pub fn dialog<V: Dialog>(
    this: &mut V,
    frame: &Frame,
    focus: &FocusHandle,
    parts: Parts,
    window: &mut Window,
    cx: &mut Context<V>,
) -> gpui::AnyElement {
    const POPS: Duration = Duration::from_millis(220);
    let palette = palette(window, cx);
    let shadows = [(0.45, [0.0, 20.0], 50.0), (0.25, [0.0, 4.0], 12.0)]
        .map(|(depth, at, blur)| cast(gpui::black().opacity(depth), at, blur, 0.0));
    let follower = this.follower();
    follower.follow(window, cx);
    let parts = follower.parts(parts.0, cx);
    let panel = div()
        .id("panel")
        .occlude()
        .relative()
        .w_full()
        .max_w(px(frame.width))
        .max_h(window.viewport_size().height * 0.85)
        .overflow_y_scroll()
        .track_scroll(follower.scroll())
        .p(px(22.0))
        .flex()
        .flex_col()
        .gap(px(frame.gap))
        .rounded(px(12.0))
        .border_1()
        .border_color(edge(palette))
        .bg(surface(palette))
        .shadow(shadows.into())
        // A press on the panel isn't one on what is around it.
        .on_click(|_, _, cx| cx.stop_propagation())
        .children(parts);
    let panel = if frame.comes_in {
        let pops = Animation::new(POPS).with_easing(curve(easing::ARRIVE));
        panel
            .with_animation("pop", pops, |panel, time| {
                panel.opacity(time).top(px(8.0 * (1.0 - time)))
            })
            .into_any_element()
    } else {
        panel.into_any_element()
    };
    let scrim = scrim(panel)
        .track_focus(focus)
        .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
        .on_click(cx.listener(|this, _, _, cx| {
            if !this.is_filled(cx) {
                this.close(cx);
            }
        }));
    if frame.comes_in {
        coming_in(scrim).into_any_element()
    } else {
        scrim.into_any_element()
    }
}

/// The words of a dialog's title.
pub fn title(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .flex()
        .min_w_0()
        .text_size(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(text).spacing(-0.01).cut())
}

/// The cross of a dialog.
pub fn cross<V: Dialog>(
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let skin = Skin::quiet(palette.dim(), false, 5.0, palette);
    button("Close", skin, true, window, cx)
        .size(px(24.0))
        .child(icon(Icon::X, 14.0))
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
}

/// What the second button of a dialog looks like, and says.
pub struct Agree {
    pub says: &'static str,
    pub can: bool,
    pub is_dangerous: bool,
}

/// The buttons at the end of a dialog.
pub fn buttons<V: Dialog>(
    agree: &Agree,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Div {
    /// `#dc2626`
    const DANGER: u32 = 0xdc_26_26;
    let skin = Skin::quiet(palette.med(), true, 7.0, palette);
    let cancel = button("Cancel", skin, true, window, cx)
        .py(px(7.0))
        .px(px(14.0));
    let cancel = words(cancel, "Cancel", 12.0, FontWeight::MEDIUM)
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
    let (fill, text) = if agree.is_dangerous {
        (gpui::rgb(DANGER).into(), gpui::white())
    } else {
        (palette.high(), ground(palette))
    };
    let skin = Skin::glassy(fill, text, agree.can, surface(palette));
    // One button whatever it says, so that it keeps the keyboard. As high as
    // the one beside it, which has a border.
    let does = button("agree", skin, agree.can, window, cx)
        .aria_label(agree.says)
        .py(px(8.0))
        .px(px(18.0));
    let does = words(does, agree.says, 12.0, FontWeight::SEMIBOLD).when(agree.can, |button| {
        button.on_click(cx.listener(|this, _, window, cx| this.agree(window, cx)))
    });
    div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .mt(px(2.0))
        .child(cancel)
        .child(does)
}

/// The one thing there is to choose, chosen.
pub fn only_choice(name: &'static str, about: &'static str, edge: Hsla, palette: Palette) -> Div {
    // As Chromium draws it in the colour of the text.
    let ring = svg()
        .data(br##"<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 13 13" fill="none"><circle cx="6.5" cy="6.5" r="6" stroke="#000"/><circle cx="6.5" cy="6.5" r="4" fill="#000"/></svg>"##)
        .flex_none()
        .size(px(13.0))
        .mt(px(2.0))
        .text_color(palette.high());
    let name = div()
        .flex()
        .text_size(px(12.5))
        .line_height(relative(1.3))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(label(name).cut());
    let about = div()
        .flex()
        .mt(px(2.0))
        .text_size(px(11.0))
        .text_color(palette.dim())
        .child(label(about).cut());
    div()
        .flex()
        .items_start()
        .gap(px(10.0))
        .py(px(9.0))
        .px(px(11.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(edge)
        .bg(palette.srf())
        .child(ring)
        .child(div().flex_1().min_w_0().child(name).child(about))
}
