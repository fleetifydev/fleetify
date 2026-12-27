//! What a routine can be started from (`TemplatesPanel`).

use fleetify_client::protocol::AgentTemplate;
use fleetify_viewmodel::navigation::Page;
use fleetify_viewmodel::routines::form::file_name;
use fleetify_viewmodel::routines::templates::{Template, TEMPLATES};
use fleetify_viewmodel::routines::Routine;
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, ElementId, FontWeight, SharedString,
    Window,
};

use super::card::lifted;
use super::kit::fitting;
use super::RoutinesPage;
use crate::assets::Icon;
use crate::plugins::kit::{button, card, edge, ground, words, Skin};
use crate::settings::parts::{filled, line, strong_line};
use crate::theme::Palette;
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

const LEAST: f32 = 280.0;
const GAP: f32 = 8.0;

impl RoutinesPage {
    pub(super) fn templates(
        &self,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = fitting(room, LEAST, GAP);
        let width = (room - GAP * f32::from(count - 1)) / f32::from(count);
        let grid = |cards: Vec<AnyElement>| {
            div()
                .grid()
                .grid_cols(count)
                .gap(px(GAP))
                .mb(px(16.0))
                .children(cards)
        };
        // Without the ready-made roles, the agents made of them go too.
        let has_personas = self.state.read(cx).lineup().features.personas;
        let agents = self.templates.iter();
        let agents = agents.filter(|agent| has_personas || agent.plugin != "builtin");
        let agents = agents.map(|agent| preset(agent, width, palette, window, cx));
        let agents: Vec<_> = agents.collect();
        let agents = (!agents.is_empty()).then(|| {
            div()
                .child(over("Agent presets", palette))
                .child(grid(agents))
        });
        let all = TEMPLATES.iter();
        let all = all.map(|template| automation(template, width, palette, window, cx));
        let all: Vec<_> = all.collect();
        div()
            .children(agents)
            .child(over("Automation presets", palette))
            .child(grid(all))
            .child(self.more_in_plugins(palette, window, cx))
    }

    fn more_in_plugins(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const SAYS: &str =
            "Looking for more? Community-built routines and integrations live in Plugins.";
        const NAME: &str = "Browse plugins";
        let skin = Skin::still(
            filled(palette),
            Some(palette.high()),
            Some(edge(palette)),
            7.0,
        );
        let browse = button(NAME, skin, true, window, cx)
            .h(px(26.0))
            .px(px(10.0));
        let browse = words(browse, NAME, 11.5, FontWeight::MEDIUM)
            // The gap of such a button, and the arrow's own.
            .child(div().ml(px(9.0)).child(icon(Icon::ArrowRight, 10.0)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.state
                    .update(cx, |state, cx| state.show(Page::Plugins, cx));
            }));
        card(palette)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .py(px(10.0))
            .px(px(14.0))
            .rounded(px(8.0))
            .text_size(px(11.5))
            .text_color(palette.low())
            .child(div().flex_1().min_w_0().child(paragraph(SAYS)))
            .child(browse)
    }
}

/// The name of a group.
fn over(name: &str, palette: Palette) -> Div {
    let name = div()
        .flex()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.dim())
        .child(label(name.to_uppercase()).spacing(0.06));
    high(16.5, name, palette).mb(px(8.0))
}

/// A ready-made agent, `width` across.
fn preset(
    agent: &AgentTemplate,
    width: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<RoutinesPage>,
) -> AnyElement {
    const FADES: std::time::Duration = std::time::Duration::from_millis(120);
    const RADIUS: f32 = 9.0;
    let key = SharedString::from(format!("agent {}", agent.name));
    let id = ElementId::Name(key);
    let card = window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let line = if hover.is_on(cx) {
            strong_line(palette)
        } else {
            line(palette)
        };
        let line = faded("edge", line, FADES, window, cx);
        let focus = own_focus("focus", window, cx);
        let ring = own_ring(is_ringed(&focus, window, cx), RADIUS, 1.0);
        let title = div()
            .flex()
            .min_w_0()
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(agent.title.clone()).cut());
        let about = paragraph(agent.description.clone())
            .in_room_of(width - 30.0)
            .most(2);
        let routine = Routine {
            name: file_name(&agent.title),
            description: agent.description.clone(),
            agent_template: Some(agent.name.clone()),
            ..Routine::default()
        };
        pressable("agent", agent.title.clone())
            .track_focus(&focus)
            .relative()
            .flex_col()
            .items_stretch()
            .size_full()
            .py(px(12.0))
            .px(px(14.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(line)
            .bg(ground(palette))
            .on_hover(hover.listen())
            .children(ring)
            .child(high(19.5, title, palette).mb(px(3.0)))
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .text_color(palette.dim())
                    .child(about),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.fill_in(routine.clone(), window, cx);
            }))
    });
    div().id(id).child(card).into_any_element()
}

/// A task to start from, `width` across.
fn automation(
    template: &'static Template,
    width: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<RoutinesPage>,
) -> AnyElement {
    let id = ElementId::Name(template.name.into());
    let card = window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let mark = div()
            .flex_none()
            .text_size(px(13.0))
            .line_height(relative(1.0))
            .child(label(template.emoji));
        let name = div()
            .flex()
            .min_w_0()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label(template.name).spacing(-0.005).cut());
        let about = paragraph(template.description).in_room_of(width - 26.0);
        let fact = |mark: Option<(Icon, f32)>, text: String| {
            let mark = mark.map(|(mark, size)| {
                div()
                    .flex_none()
                    .text_color(palette.ghost())
                    .child(icon(mark, size))
            });
            let line = div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .min_w_0()
                .children(mark)
                .child(div().flex().min_w_0().child(label(text).cut()));
            high(14.7, line, palette)
        };
        let schedule = template.schedule();
        let schedule = schedule.map(|text| fact(Some((Icon::ClockFour, 10.0)), text));
        let trigger = template.trigger;
        let trigger = trigger.map(|text| fact(Some((Icon::Zap, 9.0)), text.to_owned()));
        // Two such lines take a pixel more than in a browser, which doesn't
        // round each of them up.
        let over = f32::from(u8::from(template.works_with.is_some()));
        let works_with = template
            .works_with
            .map(|with| fact(None, format!("Works with {with}")).text_color(palette.ghost()));
        lifted(template.name, 8.0, &hover, palette, window, cx)
            .size_full()
            .py(px(10.0))
            .px(px(12.0))
            .child(
                high(
                    18.75,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(mark)
                        .child(name),
                    palette,
                )
                .mb(px(4.0)),
            )
            .child(
                div()
                    .mb(px(8.0 - over))
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .text_color(palette.low())
                    .child(about),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .mt_auto()
                    .relative()
                    .top(px(over))
                    .text_size(px(10.5))
                    .text_color(palette.dim())
                    .children(schedule)
                    .children(trigger)
                    .children(works_with),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.fill_in(template.routine(), window, cx);
            }))
    });
    div().id(id).child(card).into_any_element()
}
