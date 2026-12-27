//! "Sessions Default": the model that new sessions start with
//! (`DefaultSessionPicker` in `providers-section.tsx`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_desktop::config::{self, SessionDefault};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::agents::models::{self, AUTO};
use gpui::{
    canvas, div, prelude::*, px, Bounds, Context, DismissEvent, Div, Entity, FontWeight,
    MouseButton, Pixels, Role, SharedString, Window,
};
use gpui_base::motion::transition;
use tokio::sync::mpsc::{self, UnboundedSender};

use super::kit::words;
use super::picker::{Chosen, Hangs, ModelPicker, PicksModel};
use crate::assets::Icon;
use crate::settings::parts::{line, strong_line};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const FADES: Duration = Duration::from_millis(120);
/// The agent whose models show first while none is picked.
const FIRST: &str = "claude-code";
const EFFORT: &str = "high";

pub struct DefaultModel {
    state: Entity<AppState>,
    picked: SessionDefault,
    /// Where the button is, and the card it is in.
    at: [Rc<Cell<Bounds<Pixels>>>; 2],
    picker: Option<Entity<ModelPicker<Self>>>,
    /// Writes one after the other what is picked.
    saves: Option<UnboundedSender<SessionDefault>>,
}

impl DefaultModel {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let shared = state.read(cx);
        let dir = shared.services.data_dir();
        let picked = dir.as_deref().map(|dir| {
            let config = config::load_config_from(dir);
            config::session_default_from(&config)
        });
        let saves = dir.map(|dir| {
            let (saves, mut to_save) = mpsc::unbounded_channel::<SessionDefault>();
            shared.runtime.spawn_blocking(move || {
                while let Some(default) = to_save.blocking_recv() {
                    if let Err(error) = config::save_session_default(&dir, &default) {
                        tracing::warn!(%error, "the session default couldn't be saved");
                    }
                }
            });
            saves
        });
        Self {
            state,
            picked: picked.unwrap_or_default(),
            at: Default::default(),
            picker: None,
            saves,
        }
    }

    fn save(&self, cx: &mut Context<Self>) {
        if let Some(saves) = &self.saves {
            let _ = saves.send(self.picked.clone());
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &self.picker {
            picker.update(cx, |_, cx| cx.emit(DismissEvent));
        }
    }

    fn turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            self.close(cx);
            return;
        }
        let state = self.state.read(cx);
        let (agents, overlays) = (state.agents.clone(), state.overlays.clone());
        state
            .runtime
            .spawn(async move { agents.discover("").await });
        let (state, of, at) = (self.state.clone(), cx.entity(), self.at.clone());
        let Chosen { agent, model, .. } = self.chosen();
        let of = (&of, Hangs::Under);
        let picker = cx.new(|cx| ModelPicker::new(state, of, at, [&agent, &model], window, cx));
        cx.subscribe(&picker, |this, _, _: &DismissEvent, cx| {
            this.picker = None;
            cx.notify();
        })
        .detach();
        self.picker = Some(picker.clone());
        overlays.update(cx, |overlays, cx| overlays.open_menu(&picker, window, cx));
        cx.notify();
    }

    fn button(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let chosen = self.chosen();
        let has_one = self.picked.model.is_some();
        let groups = self.state.read(cx).lineup().groups(&chosen.agent, &[]);
        let model = Some(&*chosen.model).filter(|id| !id.is_empty());
        let is_open = self.picker.is_some();
        let hover = Hover::of("hover", window, cx);
        let edge = if is_open || hover.is_on(cx) {
            strong_line(palette)
        } else {
            line(palette)
        };
        let edge = faded("edge", edge, FADES, window, cx);
        let turns = over(Duration::from_millis(150), easing::EASE);
        let turned = if is_open { 180.0 } else { 0.0 };
        let turned = transition("arrow", turned, turns, window, cx);
        let shown = if has_one {
            let name = models::label(&groups, &chosen.agent, model);
            let has_effort =
                chosen.agent != AUTO && !models::efforts(&groups, &chosen.agent, model).is_empty();
            let effort = has_effort.then(|| {
                let effort = models::effort_label(&chosen.effort).to_owned();
                [
                    words("·", 10.0, palette.dim()).flex_none(),
                    words(effort, 11.0, palette.low()).flex_none(),
                ]
            });
            div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .child(logo(chosen.agent.clone(), 14.0))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .font_weight(FontWeight::MEDIUM)
                        .child(label(name).cut()),
                )
                .children(effort.into_iter().flatten())
        } else {
            words("Pick a default…", 12.5, palette.low())
        };
        let focus = own_focus("focus", window, cx);
        let ring = own_ring(is_ringed(&focus, window, cx), 7.0, 1.0);
        let at = self.at[0].clone();
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| {});
        let button = pressable("model", "Session default")
            .aria_expanded(is_open)
            .track_focus(&focus)
            .relative()
            .justify_between()
            .gap(px(8.0))
            .min_w(px(210.0))
            .max_w(px(340.0))
            .py(px(7.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(edge)
            .bg(palette.srf())
            .text_size(px(12.5))
            .text_color(palette.high())
            .child(places.absolute().inset(px(-1.0)))
            .children(ring)
            .child(shown)
            .child(
                div()
                    .flex_none()
                    .text_color(palette.low())
                    .child(icon(Icon::ChevronDown, 13.0).turned(turned)),
            )
            .on_hover(hover.listen())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.turn(window, cx)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .child(button)
            .children(has_one.then(|| Self::clearing(palette, window, cx)))
    }

    /// The button that forgets what is picked.
    fn clearing(palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const NAME: &str = "Clear session default";
        window.with_id("clear", |window| {
            let hover = Hover::of("hover", window, cx);
            let (color, edge) = if hover.is_on(cx) {
                (palette.high(), strong_line(palette))
            } else {
                (palette.low(), line(palette))
            };
            let color = faded("color", color, FADES, window, cx);
            let edge = faded("edge", edge, FADES, window, cx);
            let button = ringed(pressable("clear", NAME), "clear", 7.0, window, cx)
                .justify_center()
                .size(px(30.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(edge)
                .bg(palette.srf())
                .text_color(color)
                .child(icon(Icon::X, 14.0))
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.picked = SessionDefault::default();
                    this.save(cx);
                    this.close(cx);
                }));
            titled(button, NAME)
        })
    }
}

impl PicksModel for DefaultModel {
    fn chosen(&self) -> Chosen {
        let (agent, model) = self
            .picked
            .model
            .clone()
            .unwrap_or_else(|| (FIRST.to_owned(), String::new()));
        let effort = self.picked.effort.as_deref().unwrap_or(EFFORT);
        Chosen {
            agent,
            model,
            effort: effort.to_owned(),
        }
    }

    fn pick(&mut self, agent: String, model: String, cx: &mut Context<Self>) {
        self.picked.model = Some((agent, model));
        self.save(cx);
    }

    fn pick_effort(&mut self, effort: String, cx: &mut Context<Self>) {
        self.picked.effort = Some(effort);
        self.save(cx);
    }
}

impl Render for DefaultModel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = &self.state.read(cx).lineup().agents;
        let has_any = agents.iter().any(|agent| agent.connected);
        let tool = self.picked.model.as_ref();
        let tool = tool.map_or(FIRST, |(agent, _)| agent).to_owned();
        let picks = if has_any {
            self.button(palette, window, cx).into_any_element()
        } else {
            let says: SharedString = "Enable a tile below to pick a session default.".into();
            words(says, 12.0, palette.low()).into_any_element()
        };
        let texts = div()
            .flex_1()
            .min_w_0()
            .child(
                words("Sessions Default", 13.0, palette.high()).font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                words(
                    "Pre-selected when you start a new session.",
                    11.5,
                    palette.dim(),
                )
                .mt(px(1.0)),
            );
        let at = self.at[1].clone();
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| {});
        div()
            .id("default model")
            .relative()
            .mb(px(18.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .role(Role::Group)
            .flex()
            .items_center()
            .gap(px(12.0))
            .py(px(13.0))
            .px(px(16.0))
            .child(places.absolute().size_full().top_0().left_0())
            .child(logo(tool, 20.0))
            .child(texts)
            .child(picks)
    }
}
