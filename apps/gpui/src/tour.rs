//! The tour of the first launch (`onboarding/first-launch-tour.tsx`): it dims
//! the window but for the part that it speaks of, and says what that is for.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use fleetify_desktop::config;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::tour::{steps, Spot, Step};
use gpui::{
    canvas, deferred, div, point, prelude::*, px, relative, rgba, size, Animation,
    AnimationExt as _, AnyElement, App, AvailableSpace, Bounds, Context, DismissEvent, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, KeyDownEvent, PathBuilder, Pixels,
    Point, SharedString, Size, Stateful, Window,
};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::overlays::Overlays;
use crate::settings::parts::line;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, is_ringed, own_ring, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, lettered, paragraph};
use crate::ui::tooltip::titled;
use crate::ui::{high, nudged};

/// How long the window rests before the tour comes.
pub const RESTS: Duration = Duration::from_millis(450);
const FADES: Duration = Duration::from_millis(250);
const MOVES: Duration = Duration::from_millis(280);
const QUICK: Duration = Duration::from_millis(120);
const DOTS: Duration = Duration::from_millis(180);
/// How far around a part it isn't dimmed, and with which corners.
const AROUND: f32 = 2.0;
const RADIUS: f32 = 7.0;
/// Between that and the card.
const APART: f32 = 14.0;
const WIDTH: f32 = 320.0;
const PADDING: f32 = 16.0;
/// What stays free between the card and the window's edges.
const EDGE: f32 = 16.0;
/// How far above the middle of the part the card starts that is beside it.
const RAISED: f32 = 80.0;
/// How high the arrow is, and half as wide.
const ARROW: f32 = 8.0;

/// Where the parts are that the tour shows.
#[derive(Clone, Default)]
pub struct Spots(Rc<RefCell<HashMap<Spot, Weak<Place>>>>);

type Place = Cell<Bounds<Pixels>>;

impl Spots {
    /// Notes where the element is that this goes into.
    pub fn mark(&self, spot: Spot) -> impl IntoElement {
        let spots = self.0.clone();
        let note = move |bounds, window: &mut Window, _: &mut App| {
            window.with_global_id(("spot", spot as usize).into(), |id, window| {
                // GPUI drops this with the first frame that is without the
                // element, also if that is in a view it doesn't draw anew.
                window.with_element_state(id, |place: Option<Rc<Place>>, _| {
                    let place = place.unwrap_or_default();
                    place.set(bounds);
                    spots.borrow_mut().insert(spot, Rc::downgrade(&place));
                    ((), place)
                });
            });
        };
        canvas(note, |_, (), _, _| ()).absolute().inset_0()
    }

    /// Where it is, if it shows.
    fn of(&self, spot: Spot) -> Option<Bounds<Pixels>> {
        let place = self.0.borrow().get(&spot)?.upgrade()?;
        Some(place.get())
    }
}

/// Whether the user hasn't seen the tour. Where nothing can be kept, it would
/// come at every launch, so there it doesn't.
pub fn is_due(state: &AppState) -> bool {
    let dir = state.services.data_dir();
    dir.is_some_and(|dir| !config::is_tour_seen(&config::load_config_from(&dir)))
}

/// Opens the tour. False if none of its parts was drawn yet.
pub fn open(state: &Entity<AppState>, window: &mut Window, cx: &mut App) -> bool {
    let (overlays, spots) = {
        let state = state.read(cx);
        (state.overlays.clone(), state.spots.clone())
    };
    let steps = steps("Ctrl+T", "Ctrl+I");
    let Some(at) = steps.iter().position(|step| spots.of(step.spot).is_some()) else {
        return false;
    };
    let tour = cx.new(|cx| Tour {
        steps,
        at,
        spots,
        overlays: overlays.clone(),
        focus: cx.focus_handle(),
        buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
    });
    // Skipped is seen, too.
    let state = state.clone();
    cx.subscribe(&tour, move |_, _: &DismissEvent, cx| {
        let state = state.read(cx);
        if let Some(dir) = state.services.data_dir() {
            state.runtime.spawn_blocking(move || {
                // What went wrong is in the log. The tour comes once more then.
                let _ = config::save_tour_seen(&dir);
            });
        }
    })
    .detach();
    overlays.update(cx, |overlays, cx| overlays.open_dialog(&tour, window, cx));
    true
}

pub struct Tour {
    steps: [Step; 4],
    /// The step that shows.
    at: usize,
    spots: Spots,
    overlays: Entity<Overlays>,
    focus: FocusHandle,
    /// To skip it, to go back and to go on.
    buttons: [FocusHandle; 3],
}

impl EventEmitter<DismissEvent> for Tour {}

impl Focusable for Tour {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// On which side of the card its arrow is.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Where the card goes, and the tip of its arrow along that side.
struct Placed {
    at: Point<Pixels>,
    side: Side,
    tip: Pixels,
}

/// Puts a card of `card` beside `place`, or above the composer.
fn placed(spot: Spot, place: Bounds<Pixels>, card: Size<Pixels>, whole: Size<Pixels>) -> Placed {
    let apart = px(AROUND + APART);
    let edge = px(EDGE);
    let middle = place.center();
    let (at, side) = if spot == Spot::Composer {
        let x = middle.x - card.width / 2.0;
        let above = place.top() - apart - card.height;
        if above < edge {
            (point(x, place.bottom() + apart), Side::Top)
        } else {
            (point(x, above), Side::Bottom)
        }
    } else {
        let y = middle.y - px(RAISED);
        let after = place.right() + apart;
        if after + card.width > whole.width - edge {
            (point(place.left() - apart - card.width, y), Side::Right)
        } else {
            (point(after, y), Side::Left)
        }
    };
    let within = |at: Pixels, long: Pixels, whole: Pixels| at.min(whole - long - edge).max(edge);
    let at = point(
        within(at.x, card.width, whole.width),
        within(at.y, card.height, whole.height),
    );
    let tip = match side {
        Side::Left | Side::Right => {
            // Clear of the corners.
            (middle.y - at.y).min(card.height - px(22.0)).max(px(14.0))
        }
        Side::Top | Side::Bottom => {
            let least = px(20.0);
            (middle.x - at.x).min(card.width - least).max(least)
        }
    };
    Placed { at, side, tip }
}

impl Tour {
    /// Whether what the step `nth` is about shows.
    fn is_there(&self, nth: usize) -> bool {
        self.spots.of(self.steps[nth].spot).is_some()
    }

    fn before(&self) -> Option<usize> {
        (0..self.at).rev().find(|nth| self.is_there(*nth))
    }

    fn after(&self) -> Option<usize> {
        (self.at + 1..self.steps.len()).find(|nth| self.is_there(*nth))
    }

    fn go(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = if forward { self.after() } else { self.before() };
        match to {
            Some(to) => self.at = to,
            None if forward => cx.emit(DismissEvent),
            None => {}
        }
        // The button that leads back does nothing now, and keeps no keyboard.
        if self.before().is_none() && self.buttons[1].is_focused(window) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Leaves the step whose part went away meanwhile.
    fn leave_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_there(self.at) {
            let forward = self.after().is_some() || self.before().is_none();
            self.go(forward, window, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let forward = match &*event.keystroke.key {
            // A button that has the keyboard takes its own.
            "enter" if self.buttons.iter().any(|button| button.is_focused(window)) => return,
            "enter" | "right" => true,
            "left" => false,
            _ => return,
        };
        cx.stop_propagation();
        self.go(forward, window, cx);
    }

    /// The card, without its place.
    fn card(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let step = &self.steps[self.at];
        let text = |size: f32, line: f32, color: Hsla| {
            div()
                .text_size(px(size))
                .line_height(relative(line))
                .text_color(color)
        };
        // Within the padding and the border.
        const ROOM: f32 = WIDTH - 2.0 * (PADDING + 1.0);
        let there: Vec<_> = (0..self.steps.len())
            .filter(|nth| *nth == self.at || self.is_there(*nth))
            .collect();
        let nth = there.iter().take_while(|nth| **nth < self.at).count();
        let count = format!("{} / {}", nth + 1, there.len());
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .mb(px(10.0))
            .child(
                text(10.5, 1.5, palette.low())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label(count).spacing(0.4 / 10.5).tabular()),
            )
            .child(self.skip(palette, window, cx));
        let title = text(14.5, 1.35, palette.high())
            .font_weight(FontWeight::SEMIBOLD)
            .mb(px(6.0))
            .child(high(14.5 * 1.35, label(step.title), palette));
        let body = text(12.5, 1.55, palette.med())
            // One less, by which GPUI makes the text higher.
            .mb(px(13.0))
            .child(paragraph(step.body.clone()).in_room_of(ROOM));
        let foot = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(self.dots(&there, palette, window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.back(palette, window, cx))
                    .child(self.next(window, cx)),
            );
        div()
            .relative()
            .w(px(WIDTH))
            .p(px(PADDING))
            .rounded(px(12.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .shadow(vec![
                cast(gpui::black().opacity(0.55), [0.0, 18.0], 48.0, 0.0),
                cast(gpui::black().opacity(0.35), [0.0, 2.0], 6.0, 0.0),
            ])
            .child(head)
            .child(title)
            .child(body)
            .child(foot)
    }

    /// How far it is.
    fn dots(&self, there: &[usize], palette: Palette, window: &mut Window, cx: &mut App) -> Div {
        let dots = there.iter().map(|&nth| {
            window.with_id(("dot", nth), |window| {
                let is_here = nth == self.at;
                let wide = px(if is_here { 16.0 } else { 5.0 });
                let color = if is_here {
                    palette.high()
                } else {
                    line(palette)
                };
                let wide = transition("wide", wide, over(DOTS, easing::EASE), window, cx);
                let color = faded("color", color, DOTS, window, cx);
                div()
                    .flex_none()
                    .w(wide)
                    .h(px(5.0))
                    .rounded(px(3.0))
                    .bg(color)
            })
        });
        div().flex().gap(px(4.0)).children(dots.collect::<Vec<_>>())
    }

    fn skip(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = Look {
            id: "skip",
            title: "Skip tour",
            focus: &self.buttons[0],
            radius: 6.0,
            border: 0.0,
            rest: (gpui::transparent_black(), palette.low()),
            hovered: (hsla(palette.theme.color.surface.secondary), palette.high()),
            is_enabled: true,
        };
        look.button(window, cx)
            .size(px(22.0))
            .justify_center()
            // The icon falls on half a pixel, which a browser gives to the next one.
            .pt(px(1.0))
            .pl(px(1.0))
            .child(icon(Icon::X, 13.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
    }

    fn back(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_enabled = self.before().is_some();
        let clear = gpui::transparent_black();
        let look = Look {
            id: "back",
            title: "Back (←)",
            focus: &self.buttons[1],
            radius: 7.0,
            border: 1.0,
            rest: if is_enabled {
                (clear, palette.med())
            } else {
                (clear, palette.dim())
            },
            hovered: (hsla(palette.theme.color.surface.secondary), palette.high()),
            is_enabled,
        };
        look.button(window, cx)
            .gap(px(5.0))
            .py(px(6.0))
            .px(px(10.0))
            .border_1()
            .border_color(line(palette))
            .font_weight(FontWeight::MEDIUM)
            .child(icon(Icon::ArrowLeft, 12.0))
            .child(label("Back"))
            .when(is_enabled, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.go(false, window, cx)))
            })
    }

    fn next(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_last = self.after().is_none();
        let white = gpui::white();
        let look = Look {
            id: "next",
            title: if is_last {
                "Finish (Enter)"
            } else {
                "Next (Enter / →)"
            },
            focus: &self.buttons[2],
            radius: 7.0,
            border: 0.0,
            rest: (gpui::rgb(0x52_52_5b).into(), white),
            hovered: (gpui::rgb(0x3f_3f_46).into(), white),
            is_enabled: true,
        };
        look.button(window, cx)
            .gap(px(6.0))
            .py(px(6.0))
            .px(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label(if is_last { "Got it" } else { "Next" }))
            .children((!is_last).then(|| icon(Icon::ArrowRight, 12.0)))
            .on_click(cx.listener(|this, _, window, cx| this.go(true, window, cx)))
    }
}

/// How one of the card's buttons looks: what it is on, and its words.
struct Look<'a> {
    id: &'static str,
    title: &'static str,
    focus: &'a FocusHandle,
    radius: f32,
    border: f32,
    rest: (Hsla, Hsla),
    hovered: (Hsla, Hsla),
    is_enabled: bool,
}

impl Look<'_> {
    fn button(self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        window.with_id(self.id, |window| {
            let hover = Hover::of("hover", window, cx);
            let is_on = self.is_enabled && hover.is_on(cx);
            let (background, color) = if is_on { self.hovered } else { self.rest };
            let background = faded("background", background, QUICK, window, cx);
            let color = faded("color", color, QUICK, window, cx);
            let focus = self.focus.clone().tab_stop(self.is_enabled);
            let ring = is_ringed(&focus, window, cx);
            titled(pressable(self.id, self.title), self.title)
                .track_focus(&focus)
                .relative()
                .flex_none()
                .rounded(px(self.radius))
                .text_size(px(12.5))
                .line_height(relative(1.5))
                .bg(background)
                .text_color(color)
                .when(!self.is_enabled, |button| button.cursor_default())
                .on_hover(hover.listen())
                .children(own_ring(ring, self.radius, self.border))
        })
    }
}

/// Everything but the part at `hole`, dimmed, and the ring around that at
/// `ring`, which is on its way there.
fn dimmed(
    hole: Bounds<Pixels>,
    ring: Bounds<Pixels>,
    whole: Size<Pixels>,
    palette: Palette,
) -> Div {
    // A border so wide that it covers the window from everywhere in it.
    let wide = whole.width + whole.height;
    let outside = hole.dilate(wide);
    let at = |place: Bounds<Pixels>| {
        div()
            .absolute()
            .left(place.left())
            .top(place.top())
            .w(place.size.width)
            .h(place.size.height)
    };
    let dim = at(outside)
        .border(wide)
        .rounded(wide + px(RADIUS))
        .border_color(rgba(0x08_08_08_9e));
    let line = at(ring)
        .rounded(px(RADIUS))
        .border_1()
        .border_color(gpui::white().opacity(0.25));
    let edge = at(ring.dilate(px(1.0)))
        .rounded(px(RADIUS + 1.0))
        .border_1()
        .border_color(hsla(palette.theme.color.surface.secondary));
    // GPUI paints a shadow under all of its box, which here is clear: so it is
    // painted beside the box only, on each side by itself.
    let shadow = cast(gpui::black().opacity(0.5), [0.0, 12.0], 36.0, 0.0);
    let none = px(0.0);
    let sides = [
        (none, none, whole.width, ring.top()),
        (none, ring.bottom(), whole.width, whole.height),
        (none, ring.top(), ring.left(), ring.bottom()),
        (ring.right(), ring.top(), whole.width, ring.bottom()),
    ];
    let shadows = sides.map(|(left, top, right, bottom)| {
        let side = Bounds::from_corners(point(left, top), point(right.max(left), bottom.max(top)));
        let cast = at(Bounds::new(ring.origin - side.origin, ring.size))
            .rounded(px(RADIUS))
            .shadow(vec![shadow.clone()]);
        at(side).overflow_hidden().child(cast)
    });
    div()
        .relative()
        .w(whole.width)
        .h(whole.height)
        .overflow_hidden()
        .child(dim)
        .children(shadows)
        .child(edge)
        .child(line)
}

/// The arrow at the card's `side`, which points out of it.
fn arrow(card: Bounds<Pixels>, side: Side, tip: Pixels, color: Hsla, window: &mut Window) {
    let half = px(ARROW);
    // It covers the card's border.
    let out = px(ARROW - 1.0);
    let border = px(1.0);
    let corners = match side {
        Side::Left => {
            let (x, y) = (card.left(), card.top() + border + tip);
            [
                point(x + border, y - half),
                point(x - out, y),
                point(x + border, y + half),
            ]
        }
        Side::Right => {
            let (x, y) = (card.right(), card.top() + border + tip);
            [
                point(x - border, y - half),
                point(x + out, y),
                point(x - border, y + half),
            ]
        }
        Side::Top => {
            let (x, y) = (card.left() + border + tip, card.top());
            [
                point(x - half, y + border),
                point(x, y - out),
                point(x + half, y + border),
            ]
        }
        Side::Bottom => {
            let (x, y) = (card.left() + border + tip, card.bottom());
            [
                point(x - half, y - border),
                point(x, y + out),
                point(x + half, y - border),
            ]
        }
    };
    let mut path = PathBuilder::fill();
    path.move_to(corners[0]);
    path.line_to(corners[1]);
    path.line_to(corners[2]);
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// What is laid out once the window's parts have their places.
struct Scene {
    dimmed: AnyElement,
    card: AnyElement,
    at: Bounds<Pixels>,
    side: Side,
    tip: Pixels,
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let step = &self.steps[self.at];
        let (spot, title) = (step.spot, SharedString::from(step.title));
        let mut card = self.card(palette, window, cx).into_any_element();
        let spots = self.spots.clone();
        let this = cx.entity();
        let lay = move |whole: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            // Only after the frame is it clear what is no longer in it.
            window.defer(cx, move |window, cx| {
                this.update(cx, |this, cx| this.leave_gone(window, cx));
            });
            let place = spots.of(spot)?;
            let place = Bounds::new(place.origin - whole.origin, place.size);
            let room = size(
                AvailableSpace::Definite(px(WIDTH)),
                AvailableSpace::MinContent,
            );
            let size = card.layout_as_root(room, window, cx);
            let Placed { at, side, tip } = placed(spot, place, size, whole.size);
            let hole = place.dilate(px(AROUND));
            let mut moved = |id: &'static str, to: Pixels, cx: &mut App| {
                transition(id, to, over(MOVES, easing::ARRIVE), window, cx)
            };
            let ring = Bounds {
                origin: point(
                    moved("ring x", hole.left(), cx),
                    moved("ring y", hole.top(), cx),
                ),
                size: gpui::size(
                    moved("ring wide", hole.size.width, cx),
                    moved("ring high", hole.size.height, cx),
                ),
            };
            let at = point(moved("card x", at.x, cx), moved("card y", at.y, cx));
            let at = Bounds::new(whole.origin + at, size);
            let mut dimmed = dimmed(hole, ring, whole.size, palette).into_any_element();
            dimmed.prepaint_as_root(whole.origin, whole.size.into(), window, cx);
            card.prepaint_at(at.origin, window, cx);
            Some(Scene {
                dimmed,
                card,
                at,
                side,
                tip,
            })
        };
        let color = hsla(palette.theme.color.surface.card);
        let paint = move |_, scene: Option<Scene>, window: &mut Window, cx: &mut App| {
            if let Some(mut scene) = scene {
                scene.dimmed.paint(window, cx);
                scene.card.paint(window, cx);
                arrow(scene.at, scene.side, scene.tip, color, window);
            }
        };
        let fades = Animation::new(FADES).with_easing(curve(easing::EASE));
        let tour = nudged()
            .id("tour")
            .occlude()
            .track_focus(&self.focus)
            .role(gpui::Role::Dialog)
            .aria_label(title)
            // The keyboard stays with the tour, as the pointer's presses do
            // nothing but on its buttons.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_key_down(cx.listener(Self::on_key))
            .child(canvas(lay, paint).absolute().size_full())
            .with_animation("comes", fades, |tour, time| tour.opacity(time));
        let whole = lettered(div().size_full(), palette).child(tour);
        if self.overlays.read(cx).focus() == Some(&self.focus) {
            // The menus of a composer are drawn over what isn't deferred.
            deferred(whole).with_priority(PRIORITY).into_any_element()
        } else {
            // Nor is a dialog that opened over it, which would lie under it.
            whole.into_any_element()
        }
    }
}

/// Over all else that is deferred.
const PRIORITY: usize = 10;
