//! What lies under the cards: the lines, the stations where they part, and
//! the hub. While agents work it is always moving, so it is a view of its own.

use std::time::Duration;

use fleetify_tokens::Color;
use fleetify_viewmodel::fleet::lines::{Piece, Point, HUB_MIDDLE};
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::stage::HUB;
use fleetify_viewmodel::fleet::wires::{
    self, HubLook, Station, Stroke, BAR, GAP, GLOW_BLUR, GRID, LETTERS, MARK, RING, WORD,
    WORD_SIZE, WORD_SPACING,
};
use gpui::{
    canvas, div, fill, font, prelude::*, px, quad, relative, Animation, AnimationExt as _, App,
    BorderStyle, Bounds, BoxShadow, Context, Entity, FontWeight, Hsla, PathBuilder, Pixels, Render,
    Window,
};

use super::length;
use super::scene::Scene;
use crate::assets::system_ui;
use crate::launch::way_in::{Page, WayIn};
use crate::theme::{hsla, mixed, palette, Palette};
use crate::ui::text::{growing, label, width_of};

pub struct Wires {
    scene: Entity<Scene>,
    looks: wires::Wires,
}

impl Wires {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |_, _, cx| cx.notify()).detach();
        Self {
            scene,
            looks: wires::Wires::default(),
        }
    }
}

/// The hub's mark and name.
fn hub(
    scene: &Scene,
    look: HubLook,
    palette: Palette,
    window: &Window,
    cx: &App,
) -> Option<impl IntoElement> {
    let HubLook {
        scale,
        opacity: shown,
        bars,
        word: come,
        glow,
    } = look;
    let hub = scene.in_view(scene.stage.place(&Node::Hub)?);
    let k = scene.camera().2 * scale;
    let middle = (hub.x + hub.w / 2.0, hub.y + hub.h / 2.0);

    let mut family = font(system_ui(cx));
    family.weight = FontWeight::BOLD;
    let size = (WORD_SIZE * k) as f32;
    let spacing = WORD_SPACING * size * WORD.len() as f32;
    let word = f64::from(width_of(WORD, family, size, window) + spacing);
    let left = middle.0 - ((MARK + GAP) * k + word) / 2.0;
    let top = middle.1 - (HUB.h / 2.0) * k;
    let line = top + HUB_MIDDLE * k;

    let grid = MARK / GRID * k;
    let bars = bars.map(|(w, y, opacity)| {
        let h = BAR.0 * grid;
        let at = Bounds {
            origin: gpui::point(
                length(left + BAR.1 * grid),
                length(line - MARK / 2.0 * k + y * grid),
            ),
            size: gpui::size(length(w * grid), length(h)),
        };
        (at, length(h / 2.0), palette.high().opacity(opacity * shown))
    });
    let letters = Bounds {
        origin: gpui::point(
            length(left + (MARK + GAP) * k),
            length(line - WORD_SIZE * 0.36 * k),
        ),
        size: gpui::size(length(word), length(WORD_SIZE * 0.72 * k)),
    };
    let light = move |strength: f32| BoxShadow {
        color: palette.high().opacity(glow * strength * shown),
        offset: gpui::point(px(0.0), px(0.0)),
        blur_radius: length(GLOW_BLUR * k),
        spread_radius: px(0.0),
        inset: false,
    };
    let mark = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if glow > 0.0 {
                let mut around = |mut at: Bounds<Pixels>, strength: f32| {
                    at.origin += bounds.origin;
                    window.paint_drop_shadows(at, px(0.0).into(), &[light(strength)]);
                };
                around(letters, LETTERS);
                for (at, _, color) in &bars {
                    around(*at, color.a);
                }
            }
            for (mut at, radius, color) in bars {
                at.origin += bounds.origin;
                window.paint_quad(fill(at, color).corner_radii(radius));
            }
        },
    )
    .absolute()
    .inset_0();

    let name = div()
        .absolute()
        .left(length(left + (MARK + GAP) * k) - px((1.0 - come) * 6.0 * k as f32))
        .top(length(line) - px(size / 2.0))
        .w(px(if come < 1.0 {
            word as f32 * come
        } else {
            word as f32 + 2.0
        }))
        .overflow_hidden()
        .font_family(system_ui(cx))
        .font_weight(FontWeight::BOLD)
        .text_size(px(size))
        .line_height(relative(1.3))
        .mt(px(-size * 0.15))
        .text_color(palette.high().opacity(come * shown))
        .flex()
        .child(label(WORD).spacing(WORD_SPACING));
    let way = scene.way_in(cx);
    let place = way.as_ref().map(|way| {
        div()
            .absolute()
            .left(length(left))
            .top(length(line - MARK / 2.0 * k))
            .w(length((MARK + GAP) * k + word))
            .h(length(MARK * k))
            .child(way.lands_on(Page::Map))
    });
    let has_landed = way.as_ref().is_none_or(WayIn::has_landed);
    let hub = div()
        .absolute()
        .inset_0()
        .opacity(if has_landed { 1.0 } else { 0.0 });
    Some(hub.child(mark).child(name).children(place))
}

/// Draws the lines and the stations over the map's view, whose camera is
/// `(x, y, s)`.
fn paint(
    bounds: Bounds<Pixels>,
    (x, y, s): (f64, f64, f64),
    strokes: &[Stroke],
    stations: &[Station],
    (page, text): (Color, Color),
    window: &mut Window,
) {
    let tint = |share: f32, opacity: f32| -> Hsla { mixed(page, text, share).opacity(opacity) };
    let on = |at: Point| bounds.origin + gpui::point(length(at.0 * s + x), length(at.1 * s + y));
    for stroke in strokes
        .iter()
        .filter(|stroke| !stroke.course.pieces.is_empty())
    {
        let mut path = PathBuilder::stroke(length(stroke.width * s));
        path.move_to(on(stroke.course.from));
        for piece in &stroke.course.pieces {
            match *piece {
                Piece::Straight(to) => path.line_to(on(to)),
                Piece::Bend { by, to } => path.curve_to(on(to), on(by)),
            }
        }
        match path.build() {
            Ok(path) => window.paint_path(path, tint(stroke.share, stroke.opacity)),
            Err(error) => tracing::debug!(%error, "couldn't draw a line of the map"),
        }
    }
    for station in stations {
        let (radius, line) = (RING.0 * station.scale * s, RING.1 * station.scale * s);
        let radius = radius + line / 2.0;
        let across = length(radius * 2.0);
        let corner = on(station.at) - gpui::point(length(radius), length(radius));
        window.paint_quad(quad(
            Bounds::new(corner, gpui::size(across, across)),
            length(radius),
            hsla(page).opacity(station.opacity),
            length(line),
            tint(station.share, station.opacity),
            BorderStyle::Solid,
        ));
    }
}

impl Render for Wires {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let scene = self.scene.read(cx);
        let look = self.looks.at(&scene.stage, scene.stage.now());
        let hub = hub(scene, look.hub, palette, window, cx);
        let camera = scene.camera();
        let grows = scene.is_zooming() || !scene.stage.has_come(&Node::Hub);
        let breathes = scene.stage.is_working() && !scene.stage.is_reduced();
        let is_moving = self.looks.is_moving();
        let colors = palette.theme.color;
        let colors = (colors.surface.page, colors.text.primary);
        let (strokes, stations) = (look.strokes, look.stations);
        let under = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                paint(bounds, camera, &strokes, &stations, colors, window);
            },
        )
        .absolute()
        .inset_0();
        if is_moving {
            window.request_animation_frame();
        }
        let hub = hub.map(|hub| growing(grows, hub));
        let whole = div().size_full().child(under).children(hub);
        if !breathes || is_moving {
            return whole.into_any_element();
        }
        // The lines breathe so slowly that these frames are enough.
        let animation = Animation::new(Duration::from_millis(3600))
            .repeat()
            .with_max_fps(30.0);
        whole
            .with_animation("breath", animation, |whole, _| whole)
            .into_any_element()
    }
}
