//! What Fleet's page says beside the map: that Fleet is free for now
//! (`fleet/fleet-plan.tsx`), and whether the sessions that are open in other
//! apps should show (`fleet/terminal-sessions-ask.tsx`).

use std::time::Duration;

use fleetify_client::protocol::ElsewhereQuestion;
use fleetify_tokens::motion::easing;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, Animation,
    AnimationExt as _, BoxShadow, Context, Div, Entity, FontWeight, Hsla, Render, Stateful, Task,
    Window,
};

use crate::assets::{system_ui, Icon};
use crate::settings::parts::{button, Tone, Tones};
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const FREE: &str = "Fleet is free while it is in early access. It will move to a paid plan \
                    later; we'll let you know before that happens.";

/// What is beside Fleet's name while it is free.
pub fn plan_badge(palette: Palette) -> Stateful<Div> {
    titled(div().id("fleet-plan"), FREE)
        .flex_none()
        .flex()
        .items_center()
        .h(px(20.0))
        .px(px(8.0))
        .rounded_full()
        .border_1()
        .border_color(hsla(palette.theme.color.border.control))
        .text_size(px(11.0))
        .line_height(px(11.0))
        .text_color(palette.low())
        .child(label("Early access · Free for now"))
}

/// The same in full, until the user has read it.
pub fn plan_notice(
    state: &Entity<AppState>,
    room: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Div {
    let width = (room - 32.0).min(420.0);
    let known = |state: &Entity<AppState>| {
        let state = state.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            state.update(cx, |state, cx| {
                state.remembered.update(|kept| kept.knows_plan = true);
                cx.notify();
            });
        }
    };
    let strong = hsla(palette.theme.color.text.primary);
    let edge = hsla(palette.theme.color.border.control);
    let still = Tone {
        text: strong,
        fill: gpui::transparent_black(),
        edge,
    };
    let got_it = button("Got it", Tones::steady(still), 6.0, true, window, cx)
        .flex_none()
        .mt(px(8.0))
        .py(px(4.0))
        .px(px(10.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(label("Got it"))
        .on_click(known(state));
    let dismiss = ringed(
        pressable("dismiss", "Dismiss"),
        "dismiss-focus",
        3.0,
        window,
        cx,
    )
    .flex_none()
    .p(px(2.0))
    .text_color(palette.low())
    .child(icon(Icon::X, 14.0))
    .on_click(known(state));
    let shadow = cast(gpui::black().opacity(0.25), [0.0, 8.0], 24.0, 0.0);
    let says = div()
        .flex()
        .flex_col()
        .items_start()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .mb(px(2.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(strong)
                .child(label("Fleet is free during early access")),
        )
        .child(div().w_full().child(paragraph(FREE)))
        .child(got_it);
    let note = div()
        .occlude()
        .w(px(width))
        .flex()
        .items_start()
        .gap(px(12.0))
        .py(px(12.0))
        .px(px(14.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(edge)
        .bg(hsla(palette.theme.color.surface.card))
        .shadow(vec![shadow])
        .text_size(px(12.5))
        .line_height(relative(1.5))
        .text_color(palette.low())
        .child(says)
        .child(dismiss);
    div()
        .absolute()
        .top(px(56.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(note)
}

/// How often it looks again for sessions in other apps while the question
/// stands: each time starts the agents' programs.
const LOOKS: Duration = Duration::from_secs(15);

/// The question whether they should show.
pub struct Elsewhere {
    state: Entity<AppState>,
    /// How many are open there.
    open: usize,
    is_answering: bool,
    /// Asks, until the user has answered.
    looks: Option<Task<()>>,
}

impl Elsewhere {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let runtime = state.read(cx).runtime.clone();
        let client = state.read(cx).client.clone();
        let looks = cx.spawn(async move |this, cx| loop {
            let client = client.clone();
            let asked = runtime.spawn(async move { client.asks_about_elsewhere().await });
            if let Ok(Ok(ElsewhereQuestion { ask, open })) = asked.await {
                let told = this.update(cx, |this, cx| {
                    this.open = if ask { open.unwrap_or_default() } else { 0 };
                    cx.notify();
                });
                if !ask || told.is_err() {
                    return;
                }
            }
            cx.background_executor().timer(LOOKS).await;
        });
        Self {
            state,
            open: 0,
            is_answering: false,
            looks: Some(looks),
        }
    }

    fn answer(&mut self, shows: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_answering, true) {
            return;
        }
        cx.notify();
        let state = self.state.read(cx);
        let client = state.client.clone();
        let told = async move { client.show_elsewhere(shows).await };
        let told = state.runtime.spawn(told);
        cx.spawn(async move |this, cx| {
            let is_told = matches!(told.await, Ok(Ok(_)));
            let _ = this.update(cx, |this, cx| {
                this.is_answering = false;
                if is_told {
                    this.looks = None;
                    this.open = 0;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show(
        &self,
        says: &'static str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let inset = |color: Hsla, y: f32| BoxShadow {
            inset: true,
            ..cast(color, [0.0, y], 0.0, 0.0)
        };
        let (white, black) = (gpui::white(), gpui::black());
        let hover = Hover::of("show", window, cx);
        let is_lit = hover.is_on(cx) && !self.is_answering;
        // `brightness(1.05)`
        let lit = |color: u32| {
            let mut color = rgb(color);
            if is_lit {
                for part in [&mut color.r, &mut color.g, &mut color.b] {
                    *part = (*part * 1.05).min(1.0);
                }
            }
            Hsla::from(color)
        };
        let (text, from, to, shadows) = if palette.dark {
            let shadows = vec![
                inset(white.opacity(0.9), 1.0),
                inset(black.opacity(0.07), -1.0),
                cast(black.opacity(0.35), [0.0, 1.0], 2.0, 0.0),
            ];
            (0x0b_0b_0c, 0xff_ff_ff, 0xeb_eb_ef, shadows)
        } else {
            let shadows = vec![
                inset(white.opacity(0.14), 1.0),
                cast(black.opacity(0.25), [0.0, 1.0], 2.0, 0.0),
            ];
            (0xff_ff_ff, 0x2c_2c_2e, 0x1c_1c_1e, shadows)
        };
        let fill = linear_gradient(
            180.0,
            linear_color_stop(lit(from), 0.0),
            linear_color_stop(lit(to), 1.0),
        );
        ringed(pressable("show", says), "show-focus", 14.0, window, cx)
            .flex_none()
            .h(px(28.0))
            .px(px(14.0))
            .rounded(px(14.0))
            .bg(fill)
            .shadow(shadows)
            .font_weight(FontWeight(590.0))
            .text_size(px(12.5))
            .line_height(px(12.5))
            .text_color(rgb(text))
            .on_hover(hover.listen())
            .child(label(says).spacing(-0.01))
            .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx)))
            .when(self.is_answering, |button| {
                button.opacity(0.6).cursor_default()
            })
    }
}

impl Render for Elsewhere {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.open == 0 {
            return div().into_any_element();
        }
        let palette = palette(window, cx);
        let tones = if palette.dark {
            [0xf0_f0_f0, 0x90_90_90, 0x55_55_55]
        } else {
            [0x1f_1f_1f, 0x73_73_73, 0xb3_b3_b3]
        };
        let [strong, text, quiet] = tones.map(|tone| Hsla::from(rgb(tone)));
        let (says, shows) = if self.open == 1 {
            let says = "A session is open in another app. List it here? Fleet sees it read-only \
                        and never sends it work.";
            (says.to_owned(), "Show it here")
        } else {
            let says = format!(
                "{} sessions are open in other apps. List them here? Fleet sees them read-only \
                 and never sends them work.",
                self.open
            );
            (says, "Show them here")
        };
        let hover = Hover::of("later", window, cx);
        let is_on = hover.is_on(cx) && !self.is_answering;
        let later = if is_on { strong } else { quiet };
        let later = faded("later", later, Duration::from_millis(150), window, cx);
        let later = ringed(
            pressable("later", "Not now"),
            "later-focus",
            6.0,
            window,
            cx,
        )
        .flex_none()
        .h(px(28.0))
        .px(px(4.0))
        .text_size(px(12.5))
        .line_height(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(later)
        .on_hover(hover.listen())
        .child(label("Not now"))
        .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)))
        .when(self.is_answering, |button| {
            button.opacity(0.6).cursor_default()
        });
        let show = self.show(shows, palette, window, cx);
        let coming = Animation::new(Duration::from_millis(400)).with_easing(curve(easing::EASE));
        div()
            .id("elsewhere")
            .occlude()
            .flex()
            .items_center()
            .gap(px(14.0))
            .font_family(system_ui(cx))
            .text_size(px(13.0))
            .line_height(relative(1.3))
            .text_color(text)
            .child(label(says).spacing(-0.006))
            .child(show)
            .child(later)
            .with_animation("comes", coming, |line, time| line.opacity(time))
            .into_any_element()
    }
}
