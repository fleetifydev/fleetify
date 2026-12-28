//! What happened across the fleet, at the right of the map (`ActivityPanel` in
//! `fleet/fleet-tools.tsx`).

use std::time::Duration;

use fleetify_viewmodel::fleet::feed::{ago, EntryKind};
use fleetify_viewmodel::fleet::unfold::EASE;
use gpui::{
    div, font, prelude::*, px, relative, Animation, AnimationExt as _, Context, Div, Entity,
    FontWeight, Render, SharedString, Stateful, Window,
};

use super::scene::{unix_now, Scene};
use super::{colored, small_button, AMBER, GREEN, RED};
use crate::assets::{mono, Icon};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::rich::{rich, Look};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{closed_up, label, width_of};

/// How wide the panel is, and how far from the right of the map.
const WIDTH: f32 = 300.0;
const ASIDE: f32 = 14.0;
/// The room it needs, with what it comes in through.
pub const ROOM: f32 = WIDTH + ASIDE;
const COMES: Duration = Duration::from_millis(220);
const SLIDES: f32 = 10.0;

const TEXT: f32 = 13.0;
const LINE: f32 = 17.0;
const TIME: f32 = 10.5;
const SIGN: f32 = 12.0;
const GAP: f32 = 9.0;
/// Of a row, without what is said and when.
const AROUND: f32 = 2.0 + 2.0 * (4.0 + 8.0) + SIGN + 2.0 * GAP;

/// A line of it, as it is drawn.
#[derive(PartialEq)]
struct Row {
    session: String,
    kind: EntryKind,
    title: SharedString,
    text: SharedString,
    when: String,
}

pub struct Feed {
    scene: Entity<Scene>,
    rows: Vec<Row>,
    scroll: SmoothScroll,
}

impl Feed {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |this, _, cx| {
            let rows = this.read(cx);
            if this.rows != rows {
                this.rows = rows;
                cx.notify();
            }
        })
        .detach();
        let mut feed = Self {
            scene,
            rows: Vec::new(),
            scroll: SmoothScroll::default(),
        };
        feed.rows = feed.read(cx);
        feed
    }

    fn read(&self, cx: &Context<Self>) -> Vec<Row> {
        let scene = self.scene.read(cx);
        let now = unix_now();
        let entries = scene.feed.iter().map(|entry| Row {
            session: entry.session.clone(),
            kind: entry.kind,
            title: scene.title_of(&entry.session),
            text: closed_up(&entry.text).into(),
            when: ago(now, entry.at),
        });
        entries.collect()
    }

    fn row(
        &self,
        nth: usize,
        row: &Row,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let dot = |across: f32, color| div().size(px(across)).rounded_full().bg(color);
        let (sign, says) = match row.kind {
            EntryKind::Needs => (dot(6.0, colored(AMBER)), colored(AMBER)),
            EntryKind::Failed => (dot(6.0, colored(RED)), colored(RED)),
            EntryKind::Step => (dot(4.0, palette.ghost()), palette.dim()),
            EntryKind::Done => {
                let check = icon(Icon::Check, 11.0).stroke(2.6);
                let check = div().text_color(colored(GREEN)).child(check);
                (check, palette.dim())
            }
            EntryKind::Started => {
                let arrow = icon(Icon::ArrowUp, 11.0).stroke(2.4);
                let arrow = div().text_color(palette.ghost()).child(arrow);
                (arrow, palette.dim())
            }
        };
        let family = mono(cx);
        let time = width_of(&row.when, font(family.clone()), TIME, window).ceil();
        let title = Look {
            color: Some(palette.med()),
            weight: Some(FontWeight::SEMIBOLD),
            ..Look::default()
        };
        let text = Look {
            color: Some(says),
            ..Look::default()
        };
        // The space between them is of neither.
        let words = rich(vec![
            (row.title.clone(), title),
            (" ".into(), Look::default()),
            (row.text.clone(), text),
        ]);
        let session = row.session.clone();
        pressable(("entry", nth), format!("{} {}", row.title, row.text))
            .w_full()
            .items_start()
            .gap(px(GAP))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(7.0))
            .hover(|style| style.bg(palette.srf()))
            .text_size(px(TEXT))
            .line_height(px(LINE))
            .text_color(palette.dim())
            .child(
                div()
                    .flex_none()
                    .w(px(SIGN))
                    .h(px(LINE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(sign),
            )
            .child(words.within(px(WIDTH - AROUND - time)).most(2))
            .child(
                div()
                    .flex_none()
                    .font_family(family)
                    .text_size(px(TIME))
                    .text_color(palette.ghost())
                    .child(label(row.when.clone())),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.scene
                    .update(cx, |scene, cx| scene.go_to_session(&session, window, cx));
            }))
    }

    fn header(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let key = div()
            .min_w(px(16.0))
            .h(px(16.0))
            .px(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(palette.srf())
            .text_size(px(10.0))
            .line_height(relative(1.0))
            .text_color(palette.dim())
            .child(label("L"));
        let close = small_button("close", "Close", palette)
            .child(icon(Icon::X, 12.0))
            .on_click(cx.listener(|this, _, _, cx| this.scene.update(cx, Scene::toggle_feed)));
        div()
            .flex_none()
            .h(px(38.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .pl(px(12.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(icon(Icon::Activity, 13.0))
            .child(label("Activity"))
            .child(key)
            .child(div().flex_1())
            .child(close)
    }
}

impl Render for Feed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let colors = &palette.theme.color;
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(nth, row)| self.row(nth, row, palette, window, cx))
            .collect();
        let empty = rows.is_empty().then(|| {
            div()
                .flex()
                .justify_center()
                .px(px(8.0))
                .py(px(24.0))
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(label("Nothing yet"))
        });
        let list = self
            .scroll
            .area("entries", window, cx)
            .p(px(4.0))
            .children(empty)
            .children(rows);
        let list = self.scroll.with_thumb("entries", list, palette);
        let foot = div()
            .flex_none()
            .h(px(28.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(12.0))
            .border_t_1()
            .border_color(hsla(colors.border.subtle))
            .text_size(px(10.5))
            .text_color(palette.ghost())
            .child(icon(Icon::CornerDownLeft, 10.0))
            .child(label("Click a line to go to its agent"));
        let panel = div()
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(colors.border.strong))
            // As the palette, it covers what today's blurs.
            .bg(hsla(colors.surface.sidebar))
            .shadow(vec![cast(
                gpui::black().opacity(0.7),
                [0.0, 18.0],
                44.0,
                -20.0,
            )])
            .child(self.header(palette, cx))
            .child(list.flex_1().min_h_0())
            .child(foot);
        let comes = Animation::new(COMES).with_easing(curve(EASE));
        div()
            .relative()
            .size_full()
            .child(panel.with_animation("comes", comes, |panel, come| {
                panel.opacity(come).right(px(ASIDE - SLIDES * (1.0 - come)))
            }))
    }
}
