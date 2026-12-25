//! The top of Fleet's panel: its figures, what is done to all sessions, what
//! may need a look, and what the routers do.

use std::time::Duration;

use fleetify_viewmodel::fleet::panel::{About, Figures, Remark, RouterLine};
use gpui::{div, prelude::*, px, relative, Context, Div, FontWeight, Hsla, Window};

use super::parts::Kit;
use super::FleetPanel;
use crate::assets::{Icon, FAMILY};
use crate::fleet::{colored, AMBER, BLUE, GREEN, RED};
use crate::settings::parts::{line, strong_line};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph, width_of};

const HOVERS: Duration = Duration::from_millis(100);

/// What the panel offers to do to all sessions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum All {
    CatchUp,
    Stop,
    ArchiveIdle,
}

impl Kit {
    pub fn figures(&self, figures: &Figures) -> Div {
        let some = |count: usize, color: u32| (count > 0).then(|| colored(color));
        let count = |count: usize| count.to_string();
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(18.0))
            .child(self.figure(count(figures.agents), "Agents", None))
            .child(self.figure(count(figures.active), "Active", some(figures.active, GREEN)))
            .child(self.figure(count(figures.idle), "Idle", None))
            .child(self.figure(
                count(figures.pending),
                "Pending",
                some(figures.pending, AMBER),
            ))
            .child(self.figure(figures.spent.clone(), "Spent", None))
            .child(self.figure(figures.tokens.clone(), "Tokens", None))
    }

    fn figure(&self, value: String, name: &str, color: Option<Hsla>) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .items_start()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(22.0))
                    .line_height(relative(1.0))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(color.unwrap_or(self.palette.high()))
                    .child(label(value).spacing(-0.025).tabular()),
            )
            .child(
                div()
                    .text_size(px(9.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.palette.ghost())
                    .child(label(name.to_uppercase()).spacing(0.08)),
            )
    }

    pub fn act(
        &self,
        name: &'static str,
        sign: Icon,
        act: All,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> impl IntoElement {
        let palette = self.palette;
        window.with_id(name, |window| {
            let hover = Hover::of("hover", window, cx);
            let on = hover.is_on(cx);
            let text = match (act, on) {
                (All::Stop, _) => colored(RED),
                (_, true) => palette.high(),
                (_, false) => palette.med(),
            };
            let fill = palette.srf().opacity(if on { 1.0 } else { 0.0 });
            let edge = if on {
                strong_line(palette)
            } else {
                line(palette)
            };
            let text = faded("text", text, HOVERS, window, cx);
            let fill = faded("fill", fill, HOVERS, window, cx);
            let edge = faded("edge", edge, HOVERS, window, cx);
            ringed(pressable(name, name), name, 5.0, window, cx)
                .flex_none()
                .gap(px(5.0))
                .py(px(4.0))
                .px(px(9.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(edge)
                .bg(fill)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text)
                .on_hover(hover.listen())
                .child(icon(sign, 10.0).stroke(2.2))
                .child(div().relative().top(px(1.0)).child(label(name)))
                .on_click(cx.listener(move |this, _, window, cx| this.act(act, window, cx)))
        })
    }

    /// What may need a look.
    pub fn remarks(
        &self,
        remarks: &[Remark],
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> Option<Div> {
        if remarks.is_empty() {
            return None;
        }
        let rows = remarks.iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(nth, remark)| self.remark(nth, remark, window, cx))
            .collect();
        Some(
            self.part()
                .pb(px(12.0))
                .gap(px(7.0))
                .child(self.capitals("Observations"))
                .child(div().flex().flex_col().gap(px(4.0)).children(rows)),
        )
    }

    fn remark(
        &self,
        nth: usize,
        remark: &Remark,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let (sign, color, leads) = match &remark.about {
            About::Untouched => (Icon::CircleAlert, colored(AMBER), Some("Review")),
            About::Waiting(_) => (Icon::CircleAlert, colored(AMBER), Some("Jump in")),
            About::Shared => (Icon::Sparkles, colored(BLUE), None),
        };
        // The part's sides, the row's own, its lines, its sign and its gaps.
        let mut room = self.room - 28.0 - 16.0 - 3.0 - 11.0 - 8.0;
        let lead = leads.map(|name| {
            let font = gpui::Font {
                weight: FontWeight::SEMIBOLD,
                ..gpui::font(FAMILY)
            };
            room -= width_of(name, font, 10.5, window) + 3.0 + 9.0 + 8.0;
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.0))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.low())
                .child(label(name))
                .child(icon(Icon::ArrowRight, 9.0).stroke(2.4))
        });
        let row = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .py(px(6.0))
            .pl(px(10.0))
            .pr(px(8.0))
            .rounded(px(5.0))
            .border_t_1()
            .border_r_1()
            .border_b_1()
            .border_color(line(palette))
            // Its left edge has a colour of its own, and so is a border of
            // its own.
            .child(
                div()
                    .absolute()
                    .top(px(-1.0))
                    .bottom(px(-1.0))
                    .left_0()
                    .w(px(8.0))
                    .rounded_l(px(5.0))
                    .border_l_2()
                    .border_color(color),
            )
            .child(div().text_color(color).child(icon(sign, 11.0).stroke(2.2)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.5))
                    .line_height(relative(1.35))
                    .text_color(palette.med())
                    .child(paragraph(remark.text.clone()).within(px(room)).most(2)),
            )
            .children(lead);
        let about = remark.about.clone();
        if about == About::Shared {
            return row.into_any_element();
        }
        window.with_id(("remark", nth), |window| {
            let hover = Hover::of("hover", window, cx);
            let fill = palette
                .srf()
                .opacity(if hover.is_on(cx) { 1.0 } else { 0.0 });
            let fill = faded("fill", fill, HOVERS, window, cx);
            let press = pressable(("remark", nth), remark.text.clone());
            ringed(press, "remark", 5.0, window, cx)
                .rounded(px(5.0))
                .bg(fill)
                .on_hover(hover.listen())
                .child(row)
                .on_click(cx.listener(move |this, _, window, cx| match &about {
                    About::Waiting(id) => {
                        this.state.update(cx, |state, cx| state.open_chat(id, cx));
                    }
                    About::Untouched | About::Shared => this.act(All::ArchiveIdle, window, cx),
                }))
                .into_any_element()
        })
    }

    pub fn router(&self, lines: &[RouterLine]) -> Option<Div> {
        if lines.is_empty() {
            return None;
        }
        let palette = self.palette;
        let heading = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pt(px(10.0))
            .pb(px(7.0))
            .px(px(14.0))
            .child(
                div()
                    .text_color(palette.ghost())
                    .child(icon(Icon::GitBranch, 10.0)),
            )
            .child(self.capitals("Router"));
        let rows = lines.iter().map(|one| {
            let orange = colored(AMBER);
            let badge = one.fell_back.then(|| {
                div()
                    .flex_none()
                    .ml(px(6.0))
                    .px(px(5.0))
                    .rounded(px(4.0))
                    .bg(orange.opacity(0.12))
                    .text_size(px(9.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(orange)
                    .child(label("fallback"))
            });
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .py(px(2.0))
                .px(px(14.0))
                .text_size(px(11.0))
                .line_height(px(17.6))
                .child(
                    div()
                        .flex_none()
                        .w(px(62.0))
                        .text_size(px(10.0))
                        .text_color(palette.ghost())
                        .child(label(one.label).spacing(0.02)),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .min_w_0()
                        .text_color(palette.low())
                        .child(label(one.text.clone()).cut())
                        .children(badge),
                )
        });
        Some(div().pb(px(6.0)).child(heading).children(rows))
    }
}
