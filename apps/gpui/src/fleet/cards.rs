//! The nodes of Fleet's map: the cards, the projects' names, the rows for
//! what is finished, and the ring around what is selected.

use std::time::Duration;

use fleetify_viewmodel::fleet::face::text_size;
use fleetify_viewmodel::fleet::layout::{NodeState, Placed, Side, TreeColumn};
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::motion::RING;
use fleetify_viewmodel::fleet::selection::numbered;
use gpui::{
    div, prelude::*, px, rgba, AnyElement, BoxShadow, Context, Div, Entity, FontWeight, Hsla,
    Pixels, Render, SharedString, Stateful, Window,
};

use super::card::{face, Scale};
use super::scene::{fold_text, Scene, Spot, DOT, HEAD_GAP, HEAD_TEXT};
use super::{bounds, colored, length, urgent, AMBER, RED};
use crate::assets::{mono, system_ui, Icon};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::faded;
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const RADIUS: f32 = 14.0;
/// How long a card's line takes to change its colour.
const FADE: Duration = Duration::from_millis(280);
/// How far out of the view a node is still drawn, for its shadow.
const MARGIN: f64 = 40.0;
/// The ring of a card that changed its state: it opens until here, then grows
/// as it goes out.
const RING_OPENS: f32 = 0.18;
const RING_WIDTHS: [f32; 2] = [3.0, 16.0];

pub struct Cards {
    scene: Entity<Scene>,
}

impl Cards {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |_, _, cx| cx.notify()).detach();
        Self { scene }
    }
}

/// Where a node is drawn, how large and how strong.
struct Drawn {
    at: Placed,
    scale: f32,
    opacity: f32,
}

/// Everything on the map is as large as the camera makes it.
fn drawn(scene: &Scene, node: &Node, now: f64) -> Option<Drawn> {
    let look = scene.motion.look(node, now);
    if look.opacity <= 0.0 {
        return None;
    }
    let mut place = scene.place(node)?;
    place.x += look.slide + place.w * (1.0 - look.scale) / 2.0;
    place.y += place.h * (1.0 - look.scale) / 2.0;
    let mut at = scene.in_view(place);
    at.w *= look.scale;
    at.h *= look.scale;
    let view = scene.field();
    let is_seen = at.x < view.w + MARGIN
        && at.x + at.w > -MARGIN
        && at.y < view.h + MARGIN
        && at.y + at.h > -MARGIN;
    is_seen.then(|| Drawn {
        at,
        scale: (scene.map.camera().2 * look.scale) as f32,
        opacity: look.opacity as f32,
    })
}

fn placed(at: Placed) -> Div {
    let at = bounds(at);
    div()
        .absolute()
        .left(at.origin.x)
        .top(at.origin.y)
        .w(at.size.width)
        .h(at.size.height)
}

/// The line around a card, inside of it. One thinner than a pixel of the
/// screen is as much fainter.
fn line(color: Hsla, width: f32, scale: f32, least: Pixels) -> Div {
    let width = width * scale;
    let least = f32::from(least);
    div()
        .absolute()
        .inset_0()
        .rounded(px(RADIUS * scale))
        .border(px(width.max(least)))
        .border_color(color.opacity((width / least).min(1.0)))
}

/// The light around a card whose state changed `u` of the ring's time ago.
fn ring(state: NodeState, u: f32, scale: f32) -> BoxShadow {
    let color = match state {
        NodeState::Needs => colored(AMBER),
        NodeState::Failed => colored(RED),
        NodeState::Working => rgba(0xebeb_f0b3).into(),
        NodeState::Done => rgba(0xa0a0_a099).into(),
    };
    let ease = curve(fleetify_tokens::CubicBezier {
        x1: 0.2,
        y1: 0.7,
        x2: 0.2,
        y2: 1.0,
    });
    let [open, out] = RING_WIDTHS;
    let (width, strength) = if u < RING_OPENS {
        let u = ease(u / RING_OPENS);
        (open * u, 1.0)
    } else {
        let u = ease((u - RING_OPENS) / (1.0 - RING_OPENS));
        (open + (out - open) * u, 1.0 - u)
    };
    cast(color.opacity(strength), [0.0, 0.0], 0.0, width * scale)
}

impl Cards {
    fn card(
        &self,
        id: &str,
        state: NodeState,
        number: Option<usize>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let scene = self.scene.read(cx);
        let now = scene.now();
        let node = Node::Card(id.to_owned());
        let Drawn { at, scale, opacity } = drawn(scene, &node, now)?;
        let session = scene.session(id)?.clone();
        let says = scene.face(&session, state, cx);
        let parent = session.parent_id.as_deref();
        let parent = parent.and_then(|id| scene.session(id));
        let title = match parent.map(|parent| &parent.title) {
            Some(parent) if !parent.is_empty() => format!("Started by {parent}"),
            _ => session.title.clone(),
        };
        let zoom = scene.map.camera().2;
        let is_hovered = scene.hover == Some(Spot::Node(node.clone()));
        let is_selected = scene.selection.current() == Some(&node);
        let is_picked = scene.picked.contains(id);
        let changed = scene.rings.get(id).copied();
        let badge = number.filter(|_| scene.keyboard);

        let edge = match urgent(state) {
            Some(color) => color.opacity(0.3),
            None if is_hovered => palette.fg(0.13),
            None if is_selected => palette.fg(0.2),
            None => hsla(palette.theme.color.fleet.card_line),
        };
        let edge = window.with_id(SharedString::from(id.to_owned()), |window| {
            faded("line", edge, FADE, window, cx)
        });
        let mut shadows = palette.pick(
            vec![cast(
                gpui::black().opacity(0.8),
                [0.0, 10.0 * scale],
                30.0 * scale,
                -18.0 * scale,
            )],
            vec![
                cast(gpui::black().opacity(0.05), [0.0, scale], 2.0 * scale, 0.0),
                cast(
                    gpui::black().opacity(0.25),
                    [0.0, 10.0 * scale],
                    28.0 * scale,
                    -18.0 * scale,
                ),
            ],
        );
        if let Some((state, since)) = changed {
            shadows.push(ring(state, ((now - since) / RING) as f32, scale));
        }
        // GPUI draws them under the whole card, where they would show through as
        // it comes in.
        for shadow in &mut shadows {
            shadow.color.a *= opacity * opacity;
        }
        let least = px(1.0 / palette.scale);
        let around = if is_picked {
            line(palette.high(), 1.5, scale, least)
        } else {
            line(edge, 1.0, scale, least)
        };
        // Under the pointer, another surface lies over the line too.
        let wash = is_hovered.then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded(px(RADIUS * scale))
                .bg(palette.srf())
        });
        let text = text_size(zoom);
        let size = Scale {
            map: scale,
            text: text as f32 * scale,
        };
        // Its name keeps what the pointer finds on it apart from other cards'.
        let card = placed(at)
            .id(SharedString::from(id.to_owned()))
            .opacity(opacity)
            .rounded(px(RADIUS * scale))
            .bg(hsla(palette.theme.color.fleet.card))
            .shadow(shadows)
            .child(around)
            .children(wash)
            .child(face(&says, at.w as f32, text, size, palette, window, cx))
            .children(badge.map(|number| {
                numeral(number, urgent(state).is_some(), scale, palette).font_family(mono(cx))
            }));
        Some(if title.is_empty() {
            card
        } else {
            titled(card, title)
        })
    }

    fn head(&self, column: &TreeColumn, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let scene = self.scene.read(cx);
        if scene.merged.contains(&column.key) {
            return None;
        }
        let node = Node::Head(column.key.clone());
        let Drawn { at, scale, opacity } = drawn(scene, &node, scene.now())?;
        let is_on = scene.hover == Some(Spot::Node(node.clone()))
            || scene.selection.current() == Some(&node);
        let is_left = scene
            .map
            .placement()
            .is_some_and(|placement| placement.sides.get(&column.key) == Some(&Side::Left));
        let color = match (is_on, column.lead) {
            (true, _) => palette.high(),
            (false, true) => palette.dim(),
            (false, false) => palette.ghost(),
        };
        let dot = urgent(scene.map.project_state(&column.project)).filter(|_| column.lead);
        let dot = dot.map(|color| {
            div()
                .flex_none()
                .size(px(DOT * scale))
                .rounded_full()
                .bg(color)
        });
        let count = column.lead.then(|| {
            div()
                .flex_none()
                .text_color(palette.ghost())
                .child(label(scene.count_of(&column.project).to_string()).tabular())
        });
        let head = placed(at)
            .opacity(opacity)
            .flex()
            .items_center()
            .px(px(2.0 * scale))
            .gap(px(HEAD_GAP * scale))
            .font_family(system_ui(cx))
            .text_size(px(HEAD_TEXT * scale))
            .children(dot)
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(label(column.project.clone())),
            )
            .children(count);
        Some(if is_left {
            head.flex_row_reverse()
        } else {
            head
        })
    }

    fn fold(&self, column: &TreeColumn, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let scene = self.scene.read(cx);
        let node = Node::Fold(column.key.clone());
        let Drawn { at, scale, opacity } = drawn(scene, &node, scene.now())?;
        let color = if scene.hover == Some(Spot::Node(node)) {
            palette.high()
        } else {
            palette.ghost()
        };
        let is_unfolded = scene.map.is_unfolded(&column.project);
        let check = (!is_unfolded).then(|| icon(Icon::Check, 11.0 * scale).stroke(2.4));
        let fold = placed(at)
            .opacity(opacity)
            .flex()
            .items_center()
            .px(px(6.0 * scale))
            .gap(px(5.0 * scale))
            .font_family(system_ui(cx))
            .text_size(px(HEAD_TEXT * scale))
            .text_color(color)
            .children(check)
            .child(label(fold_text(is_unfolded, column.folded)));
        Some(fold)
    }

    /// The hub is drawn with the lines; this is what it says of itself.
    fn hub(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let scene = self.scene.read(cx);
        let Drawn { at, .. } = drawn(scene, &Node::Hub, scene.now())?;
        let says = "Click: back to the middle · double-click: close every card";
        Some(titled(placed(at).id("hub"), says))
    }

    /// The ring around what is selected. It glides from one to the next.
    fn cursor(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let scene = self.scene.read(cx);
        let at = scene.cursor.at();
        let is_on = scene.cursor.is_on();
        // Its shadow would show through it, so it has one only under a card.
        let card = scene.selection.current();
        let card = card.filter(|node| matches!(node, Node::Card(_)));
        let card = card.and_then(|node| scene.place(node));
        let is_there = card.zip(at).is_some_and(|(card, at)| {
            (card.x - at.x).abs() < 1.0
                && (card.y - at.y).abs() < 1.0
                && (card.w - at.w).abs() < 1.0
                && (card.h - at.h).abs() < 1.0
        });
        let (at, zoom) = (at.map(|at| scene.in_view(at)), scene.map.camera().2 as f32);
        let mut strength = |name: &'static str, is_on: bool| {
            let to = palette.high().opacity(if is_on { 1.0 } else { 0.0 });
            faded(name, to, FADE, window, cx).a
        };
        let shown = strength("cursor", is_on);
        let depth = shown * strength("cursor depth", is_there);
        let mut at = at.filter(|_| shown > 0.0)?;
        // The line is outside of what is selected.
        let line = f64::from(zoom);
        at.x -= line;
        at.y -= line;
        at.w += 2.0 * line;
        at.h += 2.0 * line;
        let shadows = vec![
            cast(
                gpui::black().opacity(0.8 * depth),
                [0.0, 20.0 * zoom],
                44.0 * zoom,
                -21.0 * zoom,
            ),
            cast(
                palette.high().opacity(0.09 * depth),
                [0.0, 0.0],
                22.0 * zoom,
                -3.0 * zoom,
            ),
        ];
        let ring = placed(at)
            .rounded(px(10.0 * zoom))
            .border(px(zoom))
            .border_color(palette.high().opacity(0.22 * shown));
        Some(if depth > 0.0 {
            ring.shadow(shadows)
        } else {
            ring
        })
    }
}

/// The number that jumps to a card.
fn numeral(number: usize, waits: bool, scale: f32, palette: Palette) -> Div {
    let (line, color) = if waits {
        (colored(AMBER).opacity(0.55), colored(AMBER))
    } else {
        (hsla(palette.theme.color.border.strong), palette.dim())
    };
    let corner = length(-7.0 * f64::from(scale));
    div()
        .absolute()
        .left(corner)
        .top(corner)
        .size(px(15.0 * scale))
        .rounded(px(4.0 * scale))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(line)
        .bg(hsla(palette.theme.color.surface.page))
        .text_size(px(9.5 * scale))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(label(number.to_string()))
}

impl Render for Cards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let columns = self.scene.read(cx).map.columns().to_vec();
        let numbers = numbered(&columns);
        let selected = self.scene.read(cx).selection.session().map(str::to_owned);
        let mut nodes: Vec<AnyElement> = Vec::new();
        // The card in the ring lies over the ring's shadow.
        let mut top = None;
        for column in &columns {
            nodes.extend(self.head(column, palette, cx).map(Div::into_any_element));
            for row in &column.rows {
                let number = numbers.iter().position(|id| *id == row.id);
                let number = number.map(|at| at + 1).filter(|number| *number <= 9);
                let card = self.card(&row.id, row.state, number, palette, window, cx);
                if selected.as_ref() == Some(&row.id) {
                    top = card;
                } else {
                    nodes.extend(card.map(Stateful::into_any_element));
                }
            }
            nodes.extend(self.fold(column, palette, cx).map(Div::into_any_element));
        }
        let cursor = self.cursor(palette, window, cx);
        div()
            .size_full()
            .children(self.hub(cx))
            .children(nodes)
            .children(cursor)
            .children(top)
    }
}
