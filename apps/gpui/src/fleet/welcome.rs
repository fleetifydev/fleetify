//! Fleet's own chat before anything was said in it: the greeting over the
//! composer, and under it ways to start and the programs that this computer
//! has (`LandingHeadline` and `LandingStarts` in `chat/landing-extras.tsx`).

use std::time::Duration;

use fleetify_viewmodel::settings::providers::Scan;
use gpui::{div, prelude::*, px, App, Context, Div, Entity, EventEmitter, Render, Task, Window};
use tokio::sync::watch;

use super::empty::{begin, installed, Begins, Start, STARTS};
use super::overlay::mark;
use crate::assets::system_ui;
use crate::chat::landing::{title, Greeting};
use crate::settings::redrawn_by;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

/// How high its place under the composer can be.
pub const HIGHEST: f32 = 160.0;
const QUICK: Duration = Duration::from_millis(150);

pub struct Welcome {
    state: Entity<AppState>,
    scan: watch::Receiver<Scan>,
    _redrawn: Task<()>,
}

impl EventEmitter<Begins> for Welcome {}

/// What stands over the composer.
pub fn greeting(palette: Palette, cx: &App) -> Greeting {
    const WIDE: f32 = 470.0;
    const SAYS: &str = "Say what you want built. Fleet starts the agents, keeps them moving and \
                        asks you when it needs you.";
    let shown = div()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(2.0))
        .child(mark(34.0, palette.high()))
        .child(
            div()
                .mt(px(18.0))
                .child(title("Talk to Fleetify", palette, cx)),
        )
        .child(
            div()
                .mt(px(9.0))
                .w(px(WIDE))
                .text_size(px(14.0))
                .line_height(px(21.0))
                .text_center()
                .text_color(palette.dim())
                .child(paragraph(SAYS).in_room_of(WIDE)),
        );
    Greeting {
        shown,
        height: 163.2,
        highest: 180.0,
    }
}

impl Welcome {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let setup = state.read(cx).setup.clone();
        setup.look(false);
        let scan = setup.scan();
        Self {
            _redrawn: redrawn_by(scan.clone(), cx),
            state,
            scan,
        }
    }

    fn start(
        start: &'static Start,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        window.with_id(start.name, |window| {
            let hover = Hover::of("hover", window, cx);
            let is_on = hover.is_on(cx);
            let color = if is_on { palette.high() } else { palette.med() };
            let color = faded("color", color, QUICK, window, cx);
            let wash = palette.fg(if is_on { 0.06 } else { 0.0 });
            let wash = faded("wash", wash, QUICK, window, cx);
            let button = pressable(start.name, start.name);
            ringed(button, "start", 15.0, window, cx)
                .flex_none()
                .h(px(30.0))
                .pl(px(11.0))
                .pr(px(13.0))
                .gap(px(7.0))
                .rounded_full()
                .bg(wash)
                .font_family(system_ui(cx))
                .text_size(px(12.5))
                .line_height(px(12.5))
                .text_color(color)
                .on_hover(hover.listen())
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .border_1()
                        .border_color(palette.fg(0.1)),
                )
                .child(
                    div()
                        .text_color(palette.dim())
                        .child(icon(start.icon, 13.0).stroke(1.8)),
                )
                .child(label(start.name).spacing(-0.006))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let state = this.state.clone();
                    begin(start, &state, cx);
                }))
        })
    }

    /// The programs that were found, once that is known.
    fn agents(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let found = installed(self.state.read(cx), &self.scan.borrow());
        if found.is_empty() {
            return None;
        }
        let agents = found.into_iter().map(|agent| {
            let is_out = agent.is_signed_out;
            let color = if is_out { palette.dim() } else { palette.med() };
            let shows = if is_out { 0.55 } else { 0.85 };
            let hint = is_out.then(|| div().text_color(palette.ghost()).child(label("· sign in")));
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.5))
                .line_height(px(18.75))
                .text_color(color)
                .child(div().opacity(shows).child(logo(agent.id, 14.0).grey()))
                .child(label(agent.name))
                .children(hint)
        });
        let list = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_x(px(18.0))
            .gap_y(px(6.0))
            .children(agents);
        let shown = div()
            .mt(px(28.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(9.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(17.25))
                    .text_color(palette.ghost())
                    .child(label("Your agents")),
            )
            .child(list);
        Some(shown)
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let starts: Vec<_> = STARTS
            .iter()
            .map(|start| Self::start(start, palette, window, cx).into_any_element())
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(14.0))
            .px(px(24.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.0))
                    .children(starts),
            )
            .children(self.agents(palette, cx))
    }
}
