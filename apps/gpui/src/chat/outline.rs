//! The marks at a transcript's top left, one for each thing the user said
//! (`TranscriptOutline` in `session-details.tsx`). Under the pointer they list
//! them, and a press goes there.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::outline::MOST;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, Context, Div, Role, SharedString, Stateful,
    Task, Window,
};

use crate::chat::transcript::TranscriptView;
use crate::theme::{curve, Palette};
use crate::ui::button::pressable;
use crate::ui::menu::float;
use crate::ui::motion::over;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

const TOP: f32 = 60.0;
const LEFT: f32 = 18.0;
/// How long the list stays once the pointer left it.
const STAYS: Duration = Duration::from_millis(160);
const COMES: Duration = Duration::from_millis(140);
const TURNS: Duration = Duration::from_millis(180);

/// One of the user's messages.
pub struct Ask {
    pub id: SharedString,
    pub text: SharedString,
}

#[derive(Default)]
pub struct Outline {
    pub asks: Vec<Ask>,
    is_open: bool,
    closes: Option<Task<()>>,
    list: SmoothScroll,
}

impl Outline {
    /// The pointer came over the marks or the list, or left.
    fn hover(this: &mut TranscriptView, is_over: bool, cx: &mut Context<TranscriptView>) {
        let outline = this.outline();
        if is_over {
            outline.closes = None;
            if !outline.is_open {
                outline.is_open = true;
                outline.list.reset();
                cx.notify();
            }
            return;
        }
        outline.closes = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = this.update(cx, |this, cx| {
                this.outline().is_open = false;
                cx.notify();
            });
        }));
    }

    /// Goes to the message `id`, or to the start.
    fn go(this: &mut TranscriptView, id: Option<&str>, cx: &mut Context<TranscriptView>) {
        let outline = this.outline();
        (outline.is_open, outline.closes) = (false, None);
        this.jump(id, cx);
    }

    /// `active` is the place of the last one that is passed.
    pub fn draw(
        &self,
        active: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<TranscriptView>,
    ) -> Option<Stateful<Div>> {
        if self.asks.len() < 2 {
            return None;
        }
        let first = self.asks.len().saturating_sub(MOST);
        let shown = || self.asks.iter().enumerate().skip(first);
        let turns = over(TURNS, easing::EASE);
        let marks: Vec<_> = shown()
            .map(|(nth, ask)| {
                let (wide, strong) = match (nth == active, self.is_open) {
                    (true, _) => (20.0, 0.85),
                    (false, true) => (12.0, 0.36),
                    (false, false) => (12.0, 0.22),
                };
                let id = SharedString::from(format!("mark {}", ask.id));
                let (wide, strong) = window.with_id(id, |window| {
                    let wide =
                        gpui_base::motion::transition("wide", wide, turns.clone(), window, cx);
                    let strong =
                        gpui_base::motion::transition("strong", strong, turns.clone(), window, cx);
                    (wide, strong)
                });
                div()
                    .w(px(wide))
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(palette.fg(strong))
            })
            .collect();
        let list = self.is_open.then(|| {
            let rows = shown().map(|(nth, ask)| {
                let id = ask.id.clone();
                row(id.clone(), &ask.text, nth == active, palette)
                    .on_click(cx.listener(move |this, _, _, cx| Self::go(this, Some(&id), cx)))
            });
            let rows: Vec<_> = rows.collect();
            let start = row("start".into(), "Session start", false, palette)
                .on_click(cx.listener(|this, _, _, cx| Self::go(this, None, cx)));
            let area = self
                .list
                .area("outline list", window, cx)
                .max_h(window.viewport_size().height * 0.6)
                .p(px(5.0))
                .child(start)
                .children(rows);
            float("outline", palette)
                .role(Role::Menu)
                .aria_label("What you said")
                .occlude()
                .absolute()
                .top(px(-4.0))
                .left(px(34.0))
                .min_w(px(180.0))
                .max_w(px(280.0))
                .rounded(px(11.0))
                .on_hover(cx.listener(|this, is_over, _, cx| Self::hover(this, *is_over, cx)))
                .child(area)
                .with_animation(
                    "comes",
                    Animation::new(COMES).with_easing(curve(easing::SETTLE)),
                    |list, come| list.opacity(come).top(px(3.0f32.mul_add(1.0 - come, -4.0))),
                )
        });
        let marks = div()
            .id("outline marks")
            .absolute()
            .top(px(TOP))
            .left(px(LEFT))
            .pt(px(6.0))
            .pr(px(8.0))
            .pb(px(8.0))
            .pl(px(6.0))
            .on_hover(cx.listener(|this, is_over, _, cx| Self::hover(this, *is_over, cx)))
            .child(div().flex().flex_col().gap(px(6.0)).children(marks))
            .children(list);
        Some(marks)
    }
}

fn row(id: SharedString, text: &str, is_on: bool, palette: Palette) -> Stateful<Div> {
    let text = SharedString::from(text.to_owned());
    let (wide, strong) = if is_on { (12.0, 0.85) } else { (9.0, 0.25) };
    pressable(id, text.clone())
        .role(Role::MenuItem)
        .w_full()
        .h(px(26.0))
        .px(px(8.0))
        .gap(px(10.0))
        .rounded(px(6.0))
        .text_size(px(12.5))
        .text_color(if is_on { palette.high() } else { palette.dim() })
        .hover(|row| row.bg(palette.fg(0.07)).text_color(palette.high()))
        .child(
            div()
                .flex_none()
                .w(px(wide))
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(palette.fg(strong)),
        )
        .child(div().flex().min_w_0().child(label(text).cut()))
}
