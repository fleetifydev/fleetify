//! What a plugin's versions changed (`detail/ChangelogBody.tsx`).

use fleetify_content::markdown::Content;
use fleetify_viewmodel::plugins::{is_same_version, releases};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, FontWeight, SharedString, Window};

use super::detail::{empty, DetailPage};
use super::kit::{card, edge};
use super::prose::{prose, read, Paper};
use crate::assets::mono;
use crate::theme::hsla;
use crate::ui::text::label;

/// A changelog, as its page shows it.
pub enum Changelog {
    None,
    /// One that isn't written version by version.
    Plain(Content),
    Releases(Vec<Release>),
}

pub struct Release {
    version: SharedString,
    date: Option<SharedString>,
    parts: Vec<Part>,
}

struct Part {
    title: Option<SharedString>,
    items: Vec<Content>,
}

impl Changelog {
    pub fn of(text: Option<&str>) -> Self {
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            return Self::None;
        };
        let releases = releases(text);
        if releases.is_empty() {
            return Self::Plain(read(text));
        }
        let releases = releases.into_iter().map(|release| Release {
            version: release.version.into(),
            date: release.date.map(SharedString::from),
            parts: release
                .parts
                .into_iter()
                .map(|part| Part {
                    title: (!part.title.is_empty()).then(|| part.title.into()),
                    items: part.items.iter().map(|item| read(item)).collect(),
                })
                .collect(),
        });
        Self::Releases(releases.collect())
    }

    /// Every text in it.
    pub fn texts(&self) -> Vec<&Content> {
        match self {
            Self::None => Vec::new(),
            Self::Plain(text) => vec![text],
            Self::Releases(all) => {
                let parts = all.iter().flat_map(|release| &release.parts);
                parts.flat_map(|part| &part.items).collect()
            }
        }
    }

    /// It over `paper`, with a mark at the version that is installed.
    pub fn show(
        &self,
        installed: Option<&str>,
        paper: &Paper,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> Div {
        match self {
            Self::None => empty("No changelog published.", paper.palette),
            Self::Plain(text) => {
                let text = on_card(paper, |paper| {
                    prose("changelog", text, paper, window, cx).into_any_element()
                });
                div().child(text)
            }
            Self::Releases(all) => {
                let mut shown = Vec::with_capacity(all.len());
                for (nth, release) in all.iter().enumerate() {
                    let is_installed =
                        installed.is_some_and(|version| is_same_version(&release.version, version));
                    let name = SharedString::from(format!("release {nth}"));
                    let release = window.with_id(name.clone(), |window| {
                        release.show(is_installed, paper, window, cx)
                    });
                    shown.push(
                        div()
                            .id(name)
                            .when(nth > 0, |release| {
                                release
                                    .mt(px(18.0))
                                    .pt(px(18.0))
                                    .border_t_1()
                                    .border_color(edge(paper.palette))
                            })
                            .child(release),
                    );
                }
                div().flex().flex_col().children(shown)
            }
        }
    }
}

/// A card with a text in it.
pub fn on_card(paper: &Paper, text: impl FnOnce(&Paper) -> AnyElement) -> Div {
    const BESIDE: f32 = 18.0;
    let inside = Paper {
        width: paper.width - 2.0 * (BESIDE + 1.0),
        leading: 1.6,
        ..*paper
    };
    card(paper.palette)
        .py(px(16.0))
        .px(px(BESIDE))
        .child(text(&inside))
}

impl Release {
    fn show(
        &self,
        is_installed: bool,
        paper: &Paper,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> Div {
        let palette = paper.palette;
        // 0.2 px, as part of its size.
        const SPACING: f32 = 0.2 / 13.5;
        let version = div()
            .font_family(mono(cx))
            .text_size(px(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(format!("v{}", self.version)).spacing(SPACING));
        let date = self.date.clone().map(|date| {
            div()
                .flex()
                .gap(px(8.0))
                .text_size(px(12.0))
                .child(div().text_color(palette.ghost()).child(label("·")))
                .child(div().text_color(palette.dim()).child(label(date)))
        });
        let mark = is_installed.then(|| {
            let dot = div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(hsla(palette.theme.color.official));
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(11.0))
                .text_color(palette.low())
                .child(dot)
                .child(label("Installed"))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .mb(px(12.0))
            .child(version)
            .children(date)
            .child(div().flex_1())
            .children(mark);
        let mut parts = Vec::with_capacity(self.parts.len());
        for (nth, part) in self.parts.iter().enumerate() {
            let name = SharedString::from(format!("part {nth}"));
            let shown = window.with_id(name.clone(), |window| part.show(paper, window, cx));
            parts.push(div().id(name).child(shown));
        }
        div()
            .child(head)
            .child(div().flex().flex_col().gap(px(12.0)).children(parts))
    }
}

impl Part {
    fn show(&self, paper: &Paper, window: &mut Window, cx: &mut Context<DetailPage>) -> Div {
        // The dash, and the space beside it.
        const DASH: f32 = 8.0;
        const GAP: f32 = 8.0;
        let palette = paper.palette;
        let title = self.title.clone().map(|title| {
            div()
                .flex()
                .mb(px(6.0))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.low())
                .child(label(title.to_uppercase()).spacing(0.7 / 10.5))
        });
        let paper = Paper {
            width: paper.width - DASH - GAP,
            leading: 1.5,
            ..*paper
        };
        let mut items = Vec::with_capacity(self.items.len());
        for (nth, item) in self.items.iter().enumerate() {
            let text = prose(("item", nth), item, &paper, window, cx);
            let dash = div()
                .flex()
                .flex_none()
                .w(px(DASH))
                .text_size(px(13.0))
                .line_height(gpui::relative(1.5))
                .text_color(palette.ghost())
                .child(label("–"));
            items.push(
                div()
                    .flex()
                    .items_start()
                    .gap(px(GAP))
                    .child(dash)
                    .child(div().flex_1().min_w_0().child(text)),
            );
        }
        div()
            .children(title)
            .child(div().flex().flex_col().gap(px(4.0)).children(items))
    }
}
