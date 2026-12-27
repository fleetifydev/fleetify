//! The sheet of the map's keys, at its right (`.fr-help` in
//! `fleet/fleet-roots.tsx`). It lists what works in this app so far.

use std::time::Duration;

use fleetify_viewmodel::fleet::unfold::EASE;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, Context, Div, Entity, FontWeight, Render,
    SharedString, Window,
};

use super::scene::Scene;
use super::{small_button, FIND};
use crate::assets::{mono, Icon};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};

pub const WIDTH: f32 = 380.0;
const COMES: Duration = Duration::from_millis(160);
/// Its border and padding.
const AROUND: f32 = 2.0 * (1.0 + 10.0);

const FOOT: &str = "Double-click Fleetify to close every card · double-click a project to open or \
                    close its cards · shift-click to pick several · right-click a card for more";

/// What two of the keys do depends on what is open: a card, and the feed.
type Open = (bool, bool);

pub struct Help {
    scene: Entity<Scene>,
    open: Open,
}

impl Help {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |this, scene, cx| {
            let open = Self::read(scene.read(cx));
            if this.open != open {
                this.open = open;
                cx.notify();
            }
        })
        .detach();
        let open = Self::read(scene.read(cx));
        Self { scene, open }
    }

    fn read(scene: &Scene) -> Open {
        (scene.stage.has_open_card(), scene.is_feed_open)
    }

    fn rows(&self) -> [(&'static str, &'static str); 20] {
        let (has_card, has_feed) = self.open;
        let cards = if has_card {
            "Close every card"
        } else {
            "Open the cards that need you"
        };
        let feed = if has_feed {
            "Hide the activity feed"
        } else {
            "Show the activity feed"
        };
        [
            (FIND, "Find a session or run any command"),
            ("Tab", "Next one that needs you"),
            ("⇧Tab", "Previous one that needs you"),
            ("⌫", "Back to the last selected"),
            ("H", "Back to Fleetify"),
            ("C", cards),
            ("L", feed),
            ("0", "Fit everything"),
            ("Z", "Zoom to the selection, or back out"),
            ("+", "Zoom in"),
            ("−", "Zoom out"),
            ("?", "Keyboard shortcuts"),
            ("← ↑ → ↓ j k", "Move; left and right cross over the hub"),
            ("↵", "Dive into the selected agent (Esc comes back)"),
            ("R", "Talk to it from here"),
            ("⇧O", "Go to its own page"),
            ("A D", "Allow or deny its request"),
            ("1–9", "Pick an answer, or jump to a numbered card"),
            ("Space", "Open or close the card"),
            ("Esc", "Back out"),
        ]
    }
}

fn row(key: &'static str, does: &'static str, mono: SharedString, palette: Palette) -> Div {
    div()
        .h(px(25.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex_none()
                .min_w(px(62.0))
                .h(px(16.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .bg(palette.srf())
                .font_family(mono)
                .text_size(px(10.5))
                .text_color(palette.high())
                .child(label(key)),
        )
        .child(div().flex().min_w_0().child(label(does).cut()))
}

impl Render for Help {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let colors = &palette.theme.color;
        let family = mono(cx);
        let close = small_button("close", "Close", palette)
            .child(icon(Icon::X, 12.0))
            .on_click(cx.listener(|this, _, _, cx| this.scene.update(cx, Scene::toggle_help)));
        let header = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .pb(px(6.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(icon(Icon::Keyboard, 13.0))
            .child(label("Shortcuts"))
            .child(div().flex_1())
            .child(close);
        let rows = self.rows();
        let rows = rows.map(|(key, does)| row(key, does, family.clone(), palette));
        let foot = div()
            .mt(px(8.0))
            .pt(px(8.0))
            .border_t_1()
            .border_color(hsla(colors.border.subtle))
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(palette.dim())
            .child(paragraph(FOOT).within(px(WIDTH - AROUND)));
        let comes = Animation::new(COMES).with_easing(curve(EASE));
        div()
            .id("help")
            .occlude()
            .w_full()
            .pt(px(8.0))
            .px(px(10.0))
            .pb(px(10.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(colors.border.strong))
            .bg(hsla(colors.surface.sidebar))
            .shadow(vec![cast(
                gpui::black().opacity(0.7),
                [0.0, 18.0],
                44.0,
                -18.0,
            )])
            .text_size(px(12.0))
            .text_color(palette.med())
            .child(header)
            .children(rows)
            .child(foot)
            .with_animation("comes", comes, |sheet, come| sheet.opacity(come))
    }
}
