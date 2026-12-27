//! The agent to use first, and its model (`MainAgentWidget`).

use std::rc::Rc;
use std::time::Duration;

use fleetify_host::first_setup::FirstSetup;
use fleetify_viewmodel::agents::models::Model;
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::first_setup::{Chat, Offered};
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, FontWeight, SharedString, Stateful, Task,
    Window,
};
use tokio::sync::watch;

use super::kit::{panel, placed};
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::text::label;

pub struct First {
    setup: Rc<FirstSetup>,
    chat: watch::Receiver<Chat>,
    agents: AgentsVm,
    /// The one whose model is being picked.
    of: Option<&'static Offered>,
    /// The models may still come in.
    _redrawn: Task<()>,
}

impl First {
    pub fn new(setup: Rc<FirstSetup>, agents: AgentsVm, cx: &mut Context<Self>) -> Self {
        let mut changes = agents.lineup().subscribe();
        let redrawn = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        Self {
            chat: setup.chat(),
            setup,
            agents,
            of: None,
            _redrawn: redrawn,
        }
    }

    fn models(&self, of: &Offered) -> Vec<Model> {
        self.agents.lineup().snapshot().models_of(of.id)
    }

    fn choose(&mut self, of: &'static Offered, cx: &mut Context<Self>) {
        let mut models = self.models(of);
        if models.len() > 1 {
            self.of = Some(of);
            cx.notify();
        } else {
            self.setup.pick_first(of, models.pop());
        }
    }
}

fn row(
    name: impl Into<SharedString>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = name.into();
    let key = gpui::ElementId::Name(name.clone());
    window.with_id(key.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let fill = hsla(palette.theme.color.surface.secondary);
        let fill = fill.opacity(if hover.is_on(cx) { 1.0 } else { 0.0 });
        let fill = faded("fill", fill, Duration::from_millis(120), window, cx);
        ringed(pressable(key, name.clone()), name, 5.0, window, cx)
            .on_hover(hover.listen())
            .flex_none()
            .gap(px(10.0))
            .h(px(34.0))
            .px(px(10.0))
            .my(px(1.0))
            .rounded(px(5.0))
            .bg(fill)
            .text_size(px(12.5))
            .line_height(relative(1.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
    })
}

/// The line of a name, which a browser rounds up to a pixel and GPUI down.
fn higher() -> Div {
    div().relative().top(px(-1.0))
}

impl Render for First {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let dim = hsla(palette.theme.color.text.page_tertiary);
        let panel = panel().p(px(4.0));
        let Some(of) = self.of else {
            let ready = self.chat.borrow().ready.clone();
            let rows: Vec<_> = ready
                .into_iter()
                .map(|of| {
                    row(of.name, palette, window, cx)
                        .child(logo(of.logo, 13.0))
                        .child(higher().child(label(of.name)))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(of, cx)))
                })
                .collect();
            return placed(panel.children(rows));
        };
        let back = ringed(
            pressable("back", "Back to the agents"),
            "back",
            5.0,
            window,
            cx,
        )
        .flex_none()
        .gap(px(8.0))
        .h(px(30.0))
        .px(px(10.0))
        .my(px(1.0))
        .rounded(px(5.0))
        .text_size(px(11.5))
        .line_height(relative(1.5))
        .text_color(dim)
        .child(label("←"))
        .child(logo(of.logo, 13.0))
        .child(label(format!("{} · choose a model", of.name)))
        .on_click(cx.listener(|this, _, _, cx| {
            this.of = None;
            cx.notify();
        }));
        let models: Vec<_> = self
            .models(of)
            .into_iter()
            .map(|model| {
                let window_size = model.window.clone().map(|says| {
                    div()
                        .flex_none()
                        .text_size(px(10.5))
                        .line_height(relative(1.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(dim)
                        .child(label(says))
                });
                let name = higher()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(model.label.clone()).cut());
                row(model.id.clone(), palette, window, cx)
                    .child(name)
                    .children(window_size)
                    .on_click(cx.listener(move |this, _, _, _| {
                        this.setup.pick_first(of, Some(model.clone()));
                    }))
            })
            .collect();
        placed(panel.child(back).children(models))
    }
}
