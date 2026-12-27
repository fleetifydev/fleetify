//! The sessions in Fleet's panel, and what happened last in them.

use std::time::Duration;

use fleetify_viewmodel::fleet::panel::{News, Place, Row, Standing};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, ClickEvent, Context, Div, FontWeight,
    MouseButton, MouseDownEvent, SharedString, Window,
};

use super::parts::{ring, Kit};
use super::FleetPanel;
use crate::assets::Icon;
use crate::fleet::{colored, AMBER, RED};
use crate::settings::parts::{line, strong_line};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const HOVERS: Duration = Duration::from_millis(120);
/// The most of a title that shows, and of one in the news.
const TITLE: f32 = 150.0;
const SHORT_TITLE: f32 = 70.0;

impl Kit {
    pub fn session(
        &self,
        row: &Row,
        is_fleets: bool,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let key = SharedString::from(format!("session {}", row.id));
        window.with_id(key.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let waits = row.state.standing == Standing::Waiting;
            let fill = match (waits, hover.is_on(cx)) {
                (true, _) => colored(AMBER).opacity(0.05),
                (false, true) => palette.srf(),
                (false, false) => palette.srf().opacity(0.0),
            };
            let fill = faded("fill", fill, HOVERS, window, cx);
            let strip = waits.then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top(px(12.0))
                    .bottom(px(12.0))
                    .w(px(2.0))
                    .rounded(px(2.0))
                    .bg(colored(AMBER))
            });
            let (opens, menu) = (row.id.clone(), row.id.clone());
            ringed(
                pressable(key, row.title.clone()),
                "session",
                0.0,
                window,
                cx,
            )
            .relative()
            .flex_col()
            .items_stretch()
            .w_full()
            .py(px(12.0))
            .px(px(16.0))
            .border_b_1()
            .border_color(line(palette))
            .bg(fill)
            .on_hover(hover.listen())
            .children(strip)
            .child(self.first_line(row, is_fleets, window, cx))
            .child(self.second_line(row))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open(&opens, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(&menu, event.position, window, cx);
                }),
            )
        })
    }

    fn first_line(
        &self,
        row: &Row,
        is_fleets: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let palette = self.palette;
        let logo = (!row.tool.is_empty()).then(|| logo(row.tool.clone(), 11.0));
        let end = div()
            .flex()
            .flex_none()
            .flex_col()
            .items_end()
            .child(self.word(row.state))
            .child(
                div()
                    .mt(px(2.0))
                    .font_family(self.mono.clone())
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.med())
                    .child(label(row.cost.clone()).tabular()),
            );
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .child(ring(row.state.standing, 11.0, palette, cx))
            .children(logo)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .max_w(px(TITLE))
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label(row.title.clone()).cut()),
            )
            .children(is_fleets.then(|| self.badge("FLEET", None)))
            .children(row.place.map(|place| self.place(place, window)))
            .child(div().flex_1())
            .child(end)
            .child(
                div()
                    .text_color(palette.ghost())
                    .child(icon(Icon::ChevronRight, 14.0)),
            )
    }

    fn place(&self, place: Place, _: &mut Window) -> AnyElement {
        match place {
            Place::Terminal => self
                .badge("TERMINAL", Some(Icon::SquareTerminal))
                .into_any_element(),
            Place::Background => {
                const SAYS: &str =
                    "Backgrounded Claude Code CLI session — auto-surfaced from `/background`";
                let badge = self.badge("BG", Some(Icon::Moon)).id("background");
                titled(badge, SAYS).into_any_element()
            }
        }
    }

    fn badge(&self, name: &'static str, sign: Option<Icon>) -> Div {
        let palette = self.palette;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3.0))
            .py(px(2.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.fg(0.07))
            .text_size(px(9.0))
            .font_weight(FontWeight::BOLD)
            .text_color(palette.med())
            .children(sign.map(|sign| icon(sign, 9.0).stroke(2.5)))
            .child(label(name).spacing(0.06))
    }

    fn second_line(&self, row: &Row) -> impl IntoElement {
        let palette = self.palette;
        let mut told = Vec::new();
        if let Some(project) = &row.project {
            told.push((project.clone(), palette.ghost()));
        }
        if let Some(model) = &row.model {
            told.push((model.clone(), palette.dim()));
        }
        if row.messages > 0 {
            told.push((format!("{} msg", row.messages), palette.ghost()));
        }
        let mut line = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .ml(px(19.0))
            .mt(px(4.0))
            .overflow_hidden()
            .font_family(self.mono.clone())
            .text_size(px(10.5))
            .text_color(palette.ghost());
        for (nth, (text, color)) in told.into_iter().enumerate() {
            let dot = || div().text_color(strong_line(palette)).child(label("·"));
            line = line
                .children((nth > 0).then(dot))
                .child(div().flex_none().text_color(color).child(label(text)));
        }
        line.child(div().flex_1())
            .child(div().flex_none().child(label(row.ago.clone())))
    }

    pub fn news(&self, news: &[News]) -> impl IntoElement {
        let palette = self.palette;
        let rows = news.iter().map(|one| {
            let verb = if one.failed {
                colored(RED)
            } else {
                palette.med()
            };
            let what = div()
                .flex()
                .flex_1()
                .min_w_0()
                .when(one.is_command, |what| what.font_family(self.mono.clone()))
                .child(label(one.what.clone()).cut());
            div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .py(px(3.0))
                .px(px(4.0))
                .text_size(px(10.5))
                .line_height(relative(1.4))
                .text_color(palette.dim())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .min_w(px(28.0))
                        .font_family(self.mono.clone())
                        .text_size(px(10.0))
                        .text_color(palette.ghost())
                        .child(label(one.ago.clone()).tabular()),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .max_w(px(SHORT_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.low())
                        .child(label(one.title.clone()).cut()),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(self.mono.clone())
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(verb)
                        .child(label(one.verb.clone())),
                )
                .child(what)
        });
        div()
            .flex()
            .flex_col()
            .px(px(12.0))
            .pb(px(10.0))
            .children(rows)
    }
}
