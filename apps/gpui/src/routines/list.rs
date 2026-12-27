//! The page's start: the routines, their runs, and what to start one from
//! (`ListView`).

use fleetify_viewmodel::routines::templates::TEMPLATES;
use fleetify_viewmodel::routines::Routine;
use gpui::{div, prelude::*, px, relative, AnyElement, Context, Div, FontWeight, Window};

use super::kit::{between, choices, leads, round_mark, search, Choice, Pill, Scene};
use super::RoutinesPage;
use crate::assets::Icon;
use crate::plugins::kit::{button, edge, surface, words, Skin};
use crate::state::not_here_yet;
use crate::theme::Palette;
use crate::ui::dashes::dashed;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};

/// What the list shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Active,
    Runs,
    Templates,
    Logs,
}

impl Tab {
    const ALL: [(Self, &str); 4] = [
        (Self::Active, "Active"),
        (Self::Runs, "All runs"),
        (Self::Templates, "Templates"),
        (Self::Logs, "Logs"),
    ];
}

impl RoutinesPage {
    pub(super) fn list(
        &self,
        room: f32,
        scene: &Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = scene.palette;
        let search = self
            .is_searching
            .then(|| search(&self.query, palette, window, cx).mb(px(10.0)));
        let tabs = Tab::ALL.map(|(tab, name)| Choice {
            name,
            is_on: self.tab == tab,
            count: (tab == Tab::Templates).then_some(TEMPLATES.len()),
        });
        let tabs = choices(tabs, [5.0, 11.0], palette, window, cx, |this, nth, cx| {
            this.tab = Tab::ALL[nth].0;
            cx.notify();
        });
        let content = match self.tab {
            Tab::Active => self.active(room, scene, window, cx),
            Tab::Runs => self.all_runs(room, scene, window, cx),
            Tab::Templates => self.templates(room, palette, window, cx),
            Tab::Logs => self.log(room, scene, window, cx),
        };
        div()
            .child(self.head(scene, window, cx))
            .children(search)
            .child(tabs.mb(px(14.0)))
            .child(content)
            .child(Self::foot(palette, window, cx))
            .into_any_element()
    }

    fn head(&self, scene: &Scene, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = scene.palette;
        let title = div()
            .flex()
            .text_size(px(22.0))
            .line_height(relative(1.1))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label("Routines").spacing(-0.01));
        let count = div()
            .flex()
            .relative()
            .top(px(1.0))
            .gap(px(8.0))
            .text_size(px(11.5))
            .text_color(palette.dim())
            .child(between(palette))
            .child(label(format!("{} active", scene.book.routines.len())).tabular());
        let title = div()
            .flex()
            .items_baseline()
            .gap(px(10.0))
            .min_w_0()
            .child(title)
            .child(count);
        let mut pill = |name, mark, is_on| {
            let skin = Skin::choice(is_on, true, 7.0, palette);
            let pill = button(name, skin, true, window, cx)
                .gap(px(5.0))
                .py(px(5.0))
                .px(px(10.0))
                .child(mark);
            words(pill, name, 11.5, FontWeight::MEDIUM)
        };
        let find = pill("Search", icon(Icon::Search, 11.0), self.is_searching);
        let filter = pill("Filter", icon(Icon::Funnel, 11.0), false);
        let new = pill("New routine", icon(Icon::Plus, 11.0).stroke(2.2), true);
        let find = find.on_click(cx.listener(|this, _, window, cx| {
            this.is_searching = !this.is_searching;
            if this.is_searching {
                // Once it is there to have the keyboard.
                let query = this.query.clone();
                window.on_next_frame(move |window, cx| {
                    query.update(cx, |query, cx| query.focus(window, cx));
                });
            }
            cx.notify();
        }));
        let filter = filter.on_click(cx.listener(|this, _, window, cx| {
            not_here_yet(&this.state, "The filter", window, cx);
        }));
        let new = new.on_click(cx.listener(|this, _, window, cx| {
            this.fill_in(Routine::default(), window, cx);
        }));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .mb(px(14.0))
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .child(find)
                    .child(filter)
                    .child(new),
            )
    }

    /// The routines that fit what is looked for.
    fn active(&self, room: f32, scene: &Scene, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let query = self.query.read(cx).value().trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        let fits = |routine: &Routine| has(&routine.name) || has(&routine.description);
        let shown = scene.book.routines.iter();
        let shown: Vec<_> = shown.filter(|routine| fits(routine)).collect();
        if shown.is_empty() {
            return if query.is_empty() {
                Self::nothing(scene.palette, window, cx)
            } else {
                empty(
                    "No routines match.",
                    "Try a different search.",
                    scene.palette,
                )
            };
        }
        let cards = shown.into_iter();
        let cards = cards.map(|routine| self.card(routine, room, scene, window, cx));
        let cards: Vec<_> = cards.collect();
        div().flex().flex_col().gap(px(8.0)).children(cards)
    }

    /// What shows before there is a routine.
    fn nothing(palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let plus = icon(Icon::Plus, 11.0).stroke(2.2).into_any_element();
        let new = Pill::Filled
            .button("New routine", Some(plus), palette, window, cx)
            .on_click(cx.listener(|this, _, window, cx| {
                this.fill_in(Routine::default(), window, cx);
            }));
        let browse = Pill::Outlined
            .button("Browse templates", None, palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.browse_templates(cx)));
        let title = div()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label("No routines yet"));
        let about = div()
            .text_size(px(11.5))
            .line_height(relative(1.45))
            .text_color(palette.dim())
            .child(label("Routines run on a schedule, or when you start them."));
        let box_ = div()
            .flex()
            .flex_col()
            .items_center()
            .py(px(44.0))
            .px(px(24.0))
            .bg(surface(palette))
            .child(round_mark(13.0, 32.0, palette).mb(px(10.0)))
            .child(title.mb(px(2.0)))
            .child(about.mb(px(14.0)))
            .child(div().flex().gap(px(6.0)).child(new).child(browse));
        dashed(box_, 9.0, edge(palette))
    }

    fn browse_templates(&mut self, cx: &mut Context<Self>) {
        self.tab = Tab::Templates;
        self.scroll.reset();
        cx.notify();
    }

    fn foot(palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = format!("{} templates", TEMPLATES.len());
        let count = leads(count, palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.browse_templates(cx)));
        let from_one = leads("Start from a template", palette, window, cx)
            .child(icon(Icon::ArrowRight, 10.0))
            .on_click(cx.listener(|this, _, _, cx| this.browse_templates(cx)));
        // As wide as a space.
        const SPACE: f32 = 3.0;
        let says = div()
            .flex()
            .flex_wrap()
            .items_center()
            .child(label("Need a starting point? Browse"))
            .child(count.mx(px(SPACE)))
            .child(label("— or create from scratch."));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .mt(px(26.0))
            .pt(px(14.0))
            .border_t_1()
            .border_color(edge(palette))
            .text_size(px(11.5))
            .text_color(palette.dim())
            .child(says)
            .child(from_one)
    }
}

/// What shows in place of a list with nothing in it.
pub fn empty(title: &'static str, about: &'static str, palette: Palette) -> Div {
    let title = div()
        .flex()
        .justify_center()
        .text_size(px(12.5))
        .text_color(palette.low())
        .child(label(title));
    let about = div()
        .text_size(px(11.0))
        .text_center()
        .text_color(palette.ghost())
        .child(paragraph(about));
    crate::plugins::kit::card(palette)
        .rounded(px(9.0))
        .py(px(40.0))
        .px(px(20.0))
        .child(high(18.75, title, palette).mb(px(4.0)))
        .child(about)
}
