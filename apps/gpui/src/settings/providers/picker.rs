//! The panel that a model is picked in: providers, models and effort beside
//! one another (`chat/unified-model-picker.tsx`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::agents::models::{self, source_of, Group, Model, AUTO};
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, App, Bounds, Context,
    DismissEvent, Div, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    MouseButton, Pixels, Role, SharedString, Stateful, Subscription, WeakEntity, Window,
};
use gpui_base::input::InputState;

use super::kit::{typed, words, Boxed};
use crate::assets::{mono, Icon};
use crate::settings::parts::line;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::rich::{rich, Look};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const HEIGHT: f32 = 272.0;
/// How far it is from the card.
const APART: Pixels = px(6.0);
const COMES: Duration = Duration::from_millis(140);
/// CSS's `ease-out`.
const EASE_OUT: CubicBezier = CubicBezier {
    x1: 0.0,
    y1: 0.0,
    x2: 0.58,
    y2: 1.0,
};
/// From how many models on they can be searched.
const MANY: usize = 20;

/// What a model is picked for.
pub trait PicksModel: Sized + 'static {
    fn chosen(&self) -> Chosen;

    fn pick(&mut self, agent: String, model: String, cx: &mut Context<Self>);

    fn pick_effort(&mut self, effort: String, cx: &mut Context<Self>);
}

/// Where the panel is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hangs {
    /// Under the card, at its right.
    Under,
    /// Over it, at its left.
    Over,
}

pub struct ModelPicker<V> {
    state: Entity<AppState>,
    /// Whose model it picks.
    of: WeakEntity<V>,
    hangs: Hangs,
    /// Where the button is that it opened from.
    button: Rc<Cell<Bounds<Pixels>>>,
    /// The card with the button, which it is at.
    card: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    /// The provider whose models show.
    group: String,
    /// The provider behind it, of an agent that reaches several.
    source: Option<String>,
    sources_open: bool,
    query: Entity<InputState>,
    providers: SmoothScroll,
    models: SmoothScroll,
    _redrawn: Subscription,
}

impl<V: 'static> EventEmitter<DismissEvent> for ModelPicker<V> {}

impl<V: 'static> Focusable for ModelPicker<V> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<V: PicksModel> ModelPicker<V> {
    pub fn new(
        state: Entity<AppState>,
        (of, hangs): (&Entity<V>, Hangs),
        [button, card]: [Rc<Cell<Bounds<Pixels>>>; 2],
        [agent, model]: [&str; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let groups = state.read(cx).lineup().groups(agent, &[]);
        let group = models::group_of(&groups, agent, Some(model).filter(|id| !id.is_empty()));
        let group = group.map(|group| group.id.clone()).unwrap_or_default();
        let mut picker = Self {
            _redrawn: cx.observe(of, |_, _, cx| cx.notify()),
            of: of.downgrade(),
            hangs,
            state,
            button,
            card,
            focus: cx.focus_handle(),
            group: String::new(),
            source: None,
            sources_open: false,
            query: field::field("Search models…", window, cx),
            providers: SmoothScroll::default(),
            models: SmoothScroll::default(),
        };
        picker.show(&group, window, cx);
        picker
    }

    fn show(&mut self, group: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.group == group {
            return;
        }
        group.clone_into(&mut self.group);
        self.source = None;
        self.sources_open = false;
        self.models = SmoothScroll::default();
        super::kit::clear(&self.query, window, cx);
        let groups = self.state.read(cx).lineup().groups(group, &[]);
        let is_long = groups.iter().any(|of| of.id == group && is_long(of));
        if is_long {
            let field = self.query.focus_handle(cx);
            // Once it is there to have it.
            window.on_next_frame(move |window, cx| field.focus(window, cx));
        }
        cx.notify();
    }

    fn pick(&self, agent: &str, model: &str, cx: &mut Context<Self>) {
        let _ = self
            .of
            .update(cx, |of, cx| of.pick(agent.to_owned(), model.to_owned(), cx));
    }

    fn provider(
        &self,
        group: &Group,
        chosen: &Chosen,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_auto = group.id == AUTO;
        let model = group.models.iter().find(|model| model.id == chosen.model);
        let is_chosen = if is_auto {
            chosen.agent == AUTO || chosen.model == AUTO
        } else {
            group.agent() == chosen.agent && model.is_some()
        };
        let shows = group.id == self.group;
        let count = match group.models.len() {
            1 => "1 model".to_owned(),
            count => format!("{count} models"),
        };
        let under = group.subtitle.clone().unwrap_or_else(|| match model {
            Some(model) if is_chosen => model.label.clone(),
            _ => count,
        });
        let id = ElementId::Name(group.id.clone().into());
        let (entered, pressed) = (group.id.clone(), group.id.clone());
        window.with_id(id.clone(), |window| {
            let wash = palette.fg(if shows { 0.06 } else { 0.0 });
            let wash = faded("wash", wash, Duration::from_millis(120), window, cx);
            let mark = if is_chosen {
                let check = icon(Icon::Check, 13.0).stroke(2.2);
                Some(div().flex_none().text_color(palette.high()).child(check))
            } else {
                let goes = icon(Icon::ChevronRight, 13.0);
                (!is_auto && shows).then(|| div().flex_none().text_color(palette.dim()).child(goes))
            };
            let shown = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded(px(7.0))
                .bg(palette.fg(if is_chosen { 0.09 } else { 0.05 }))
                .border_1()
                .border_color(palette.fg(0.06))
                .child(logo(group.agent().to_owned(), 14.0));
            let under_color = if is_chosen {
                palette.low()
            } else {
                palette.dim()
            };
            let texts = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(1.0))
                .child(
                    div()
                        .flex()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label(group.label.clone()).cut()),
                )
                .child(
                    div()
                        .flex()
                        .text_size(px(11.0))
                        .text_color(under_color)
                        .child(label(under).cut()),
                );
            ringed(pressable(id, group.label.clone()), "row", 8.0, window, cx)
                .w_full()
                .flex_none()
                .gap(px(10.0))
                .h(px(40.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .bg(wash)
                .text_color(palette.high())
                .child(shown)
                .child(texts)
                .children(mark)
                .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                    if *over {
                        this.show(&entered, window, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if pressed == AUTO {
                        this.pick(AUTO, AUTO, cx);
                    } else {
                        this.show(&pressed, window, cx);
                    }
                }))
                .into_any_element()
        })
    }

    /// The providers, in the groups that a line parts.
    fn rail(
        &self,
        groups: &[Group],
        chosen: &Chosen,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lineup = self.state.read(cx).lineup().clone();
        let sort = |group: &Group| {
            let is_program = lineup.agents.iter().any(|agent| {
                agent.spec.id == group.id
                    && agent.spec.kind == fleetify_viewmodel::agents::Kind::Cli
            });
            if group.id.starts_with("perplexity:") {
                2
            } else {
                usize::from(is_program)
            }
        };
        let mut last = None;
        let mut rows = Vec::new();
        for group in groups {
            let sort = sort(group);
            if last.is_some_and(|last| last != sort) {
                let hairline = div()
                    .flex_none()
                    .h(px(1.0))
                    .my(px(4.0))
                    .mx(px(6.0))
                    .bg(line(palette));
                rows.push(hairline.into_any_element());
            }
            last = Some(sort);
            rows.push(self.provider(group, chosen, palette, window, cx));
        }
        self.providers
            .area("providers", window, cx)
            .flex()
            .flex_col()
            .p(px(4.0))
            .border_r_1()
            .border_color(line(palette))
            .child(column_title("Providers", palette))
            .children(rows)
    }

    /// The provider behind the agent whose models show.
    fn source_menu(
        &self,
        sources: &[(&str, String)],
        source: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = sources.iter().find(|(id, _)| *id == source);
        let name = name.map_or_else(|| "Provider".to_owned(), |(_, name)| name.clone());
        let is_open = self.sources_open;
        let turned = gpui_base::motion::transition(
            "sources",
            if is_open { 180.0 } else { 0.0 },
            crate::ui::motion::over(Duration::from_millis(120), easing::EASE),
            window,
            cx,
        );
        let button = ringed(pressable("source", name.clone()), "source", 6.0, window, cx)
            .aria_expanded(is_open)
            .w_full()
            .justify_between()
            .gap(px(6.0))
            .py(px(5.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(div().flex().min_w_0().child(label(name).cut()))
            .child(
                div()
                    .flex_none()
                    .opacity(0.6)
                    .child(icon(Icon::ChevronDown, 13.0).turned(turned)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.sources_open = !this.sources_open;
                cx.notify();
            }));
        let list = is_open.then(|| {
            let rows = sources.iter().map(|(id, name)| {
                let is_on = *id == source;
                let picked = (*id).to_owned();
                pressable(ElementId::Name(format!("source {id}").into()), name.clone())
                    .role(Role::ListBoxOption)
                    .w_full()
                    .flex_none()
                    .justify_between()
                    .py(px(6.0))
                    .px(px(9.0))
                    .text_size(px(11.5))
                    .text_color(if is_on { palette.high() } else { palette.low() })
                    .when(is_on, |row| {
                        row.bg(palette.srf()).font_weight(FontWeight::SEMIBOLD)
                    })
                    .hover(|style| style.bg(palette.srf()))
                    .focus_visible(|style| style.bg(palette.srf()))
                    .child(div().flex().min_w_0().child(label(name.clone()).cut()))
                    .children(is_on.then(|| tick(palette)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.source = Some(picked.clone());
                        this.sources_open = false;
                        this.models = SmoothScroll::default();
                        cx.notify();
                    }))
            });
            let shadow = cast(gpui::black().opacity(0.45), [0.0, 10.0], 24.0, 0.0);
            let list = div()
                .id("sources")
                .absolute()
                .occlude()
                .top(relative(1.0))
                .mt(px(2.0))
                .left(px(6.0))
                .right(px(6.0))
                .flex()
                .flex_col()
                .max_h(px(220.0))
                .overflow_y_scroll()
                .rounded(px(6.0))
                .border_1()
                .border_color(line(palette))
                .bg(hsla(palette.theme.color.surface.popover))
                .shadow(vec![shadow])
                .children(rows);
            gpui::deferred(crate::ui::text::lettered(div(), palette).child(list)).with_priority(1)
        });
        div()
            .relative()
            .flex_none()
            .px(px(6.0))
            .pb(px(6.0))
            .child(button)
            .children(list)
    }

    fn list(
        &self,
        group: Option<&Group>,
        chosen: &Chosen,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let sources = group.map(Group::sources).unwrap_or_default();
        let own = source_of(&chosen.model);
        let known = |id: &&str| sources.iter().any(|(source, _)| source == id);
        let source = self.source.as_deref().filter(known);
        let source = source
            .or(own.filter(known))
            .or(sources.first().map(|(id, _)| *id))
            .map(str::to_owned);
        let menu = source
            .as_deref()
            .map(|source| self.source_menu(&sources, source, palette, window, cx));
        let can_search = group.is_some_and(is_long);
        let search = can_search.then(|| {
            let look = Boxed {
                radius: 6.0,
                y: 5.0,
                x: 8.0,
                size: 12.0,
                is_mono: false,
                ..Boxed::FIELD
            };
            let field = look.show(&self.query, palette, window, cx);
            field.flex_none().mx(px(6.0)).mb(px(6.0))
        });
        let query = typed(&self.query, cx);
        let looked_for = query.to_lowercase();
        let fits = |model: &&Model| {
            let of_source = source.is_none() || source_of(&model.id) == source.as_deref();
            let has = |text: &str| text.to_lowercase().contains(&looked_for);
            of_source && (!can_search || has(&model.label) || has(&model.id))
        };
        let models = group.into_iter().flat_map(|group| &group.models);
        let rows: Vec<_> = models
            .filter(fits)
            .map(|model| {
                let agent = group.map(Group::agent).unwrap_or_default();
                // Copilot has a model that is called as the choice of none is.
                let is_on = model.id == chosen.model && chosen.agent != AUTO;
                self.model(agent, model, is_on, palette, window, cx)
            })
            .collect();
        let nothing = (can_search && rows.is_empty()).then(|| {
            words(format!("No models match “{query}”."), 11.5, palette.dim())
                .py(px(8.0))
                .px(px(10.0))
        });
        let is_auto = group.is_some_and(|group| group.id == AUTO);
        let about = is_auto.then(|| {
            div()
                .py(px(10.0))
                .px(px(12.0))
                .text_size(px(12.0))
                .line_height(relative(1.5))
                .text_color(palette.low())
                .child(paragraph(
                    "Fleetify routes each message to the best model automatically (Not Diamond). \
                     Pick a provider on the left to choose a model yourself.",
                ))
        });
        let area = self
            .models
            .area("models", window, cx)
            .size_full()
            .flex()
            .flex_col()
            .children(rows)
            .children(nothing)
            .children(about);
        column(222.0)
            .border_r_1()
            .border_color(line(palette))
            .child(column_title("Models", palette))
            .children(menu)
            .children(search)
            .child(
                self.models
                    .with_thumb("models", area, palette)
                    .flex_1()
                    .min_h_0(),
            )
    }

    fn model(
        &self,
        agent: &str,
        model: &Model,
        is_on: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let window_of = model
            .window
            .clone()
            .map(|size| words(size, 10.0, palette.ghost()).font_family(mono(cx)));
        let row = choice(
            &model.id,
            model.label.clone().into(),
            is_on,
            !model.is_retired,
            palette,
            window,
            cx,
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .child(label(model.label.clone()).cut()),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.0))
                .children(window_of)
                .children(is_on.then(|| tick(palette))),
        );
        if model.is_retired {
            let row = row.opacity(0.4).cursor_not_allowed();
            return titled(row, "Retired — no longer available").into_any_element();
        }
        let picked = (agent.to_owned(), model.id.clone());
        row.on_click(cx.listener(move |this, _, _, cx| this.pick(&picked.0, &picked.1, cx)))
            .into_any_element()
    }

    fn efforts(
        &self,
        groups: &[Group],
        chosen: &Chosen,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let model = Some(&*chosen.model).filter(|id| !id.is_empty());
        let levels = models::efforts(groups, &chosen.agent, model);
        let is_enabled = !levels.is_empty();
        let rows = levels.into_iter().map(|level| {
            let is_on = level == chosen.effort;
            let name = models::effort_label(&level).to_owned();
            let shown = if level == "ultra_code" {
                gliding(name.clone()).into_any_element()
            } else {
                label(name.clone()).into_any_element()
            };
            let of = self.of.clone();
            choice(&level, name.into(), is_on, true, palette, window, cx)
                .child(shown)
                .children(is_on.then(|| tick(palette)))
                .on_click(move |_, _, cx| {
                    let _ = of.update(cx, |of, cx| of.pick_effort(level.clone(), cx));
                })
        });
        let rows: Vec<_> = rows.collect();
        let column = column(122.0)
            .child(column_title("Effort", palette))
            .children(rows);
        if is_enabled {
            column.into_any_element()
        } else {
            let column = column.id("effort").opacity(0.4);
            titled(column, "This model has no reasoning effort control").into_any_element()
        }
    }
}

/// What is picked now.
pub struct Chosen {
    pub agent: String,
    /// Empty while none is.
    pub model: String,
    pub effort: String,
}

/// Whether the models can be searched. Those of the agents never are.
fn is_long(group: &Group) -> bool {
    group.models.len() > MANY && group.sources().is_empty() && !is_agent(&group.id)
}

/// The agents that run as programs, by what their IDs have in the catalogue.
fn is_agent(id: &str) -> bool {
    models::CATALOGUED.contains(&id) || models::ASKED.contains(&id) || id == "antigravity-sdk"
}

fn column(width: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(width))
        .h(px(HEIGHT))
        .p(px(4.0))
}

fn column_title(name: &'static str, palette: Palette) -> Div {
    words(name, 11.0, palette.dim())
        .flex_none()
        // 27.5, which the rows below round down.
        .h(px(27.0))
        .pt(px(5.0))
        .px(px(9.0))
        .font_weight(FontWeight::MEDIUM)
}

fn tick(palette: Palette) -> Div {
    div()
        .flex_none()
        .text_color(palette.dim())
        .child(icon(Icon::Check, 10.0))
}

/// A row of the models and of the effort.
fn choice(
    id: &str,
    name: SharedString,
    is_on: bool,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = ElementId::Name(id.to_owned().into());
    let (hover, ring) = window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let focus = crate::ui::button::own_focus("focus", window, cx).tab_stop(is_enabled);
        (hover, focus)
    });
    let is_ringed = crate::ui::button::is_ringed(&ring, window, cx);
    let is_washed = is_on || (is_enabled && hover.is_on(cx));
    let color: Hsla = if is_on { palette.high() } else { palette.low() };
    pressable(id, name)
        .role(Role::MenuItemRadio)
        .track_focus(&ring)
        .relative()
        .w_full()
        .flex_none()
        .justify_between()
        .py(px(4.0))
        .px(px(9.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .text_color(color)
        .when(is_on, |row| row.font_weight(FontWeight::MEDIUM))
        .when(is_washed, |row| row.bg(palette.srf()))
        .on_hover(hover.listen())
        // The keyboard stays where it is.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .children(crate::ui::button::own_ring(is_ringed, 5.0, 0.0))
}

/// "Ultracode" in purples that glide along it (`.effort-ultra`), each letter in
/// one of its own.
fn gliding(text: String) -> impl IntoElement {
    const STOPS: [u32; 5] = [0x7c_3a_ed, 0xa8_55_f7, 0xc0_84_fc, 0x93_33_ea, 0x7c_3a_ed];
    let at = |along: f32| -> Hsla {
        let along = along.clamp(0.0, 1.0) * (STOPS.len() - 1) as f32;
        let stop = (along as usize).min(STOPS.len() - 2);
        let [from, to] = [stop, stop + 1].map(|stop| gpui::rgb(STOPS[stop]));
        let part = along - stop as f32;
        let mix = |from: f32, to: f32| from + (to - from) * part;
        gpui::Rgba {
            r: mix(from.r, to.r),
            g: mix(from.g, to.g),
            b: mix(from.b, to.b),
            a: 1.0,
        }
        .into()
    };
    let ease = curve(CubicBezier {
        x1: 0.42,
        y1: 0.0,
        x2: 0.58,
        y2: 1.0,
    });
    let gliding = Animation::new(Duration::from_millis(2600))
        .repeat()
        .with_max_fps(30.0);
    let count = text.chars().count().max(1) as f32;
    div()
        .flex()
        .flex_none()
        .with_animation("glide", gliding, move |words, time| {
            let way = if time < 0.5 { time } else { 1.0 - time };
            let gone = ease(way * 2.0);
            // The colours are twice as long as the word.
            let letters = text.chars().enumerate().map(|(nth, letter)| {
                let along = (gone + (nth as f32 + 0.5) / count) / 2.0;
                let look = Look {
                    color: Some(at(along)),
                    ..Look::default()
                };
                (SharedString::from(letter.to_string()), look)
            });
            words.child(rich(letters.collect()))
        })
}

impl<V: PicksModel> Render for ModelPicker<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let Ok(chosen) = self.of.read_with(cx, |of, _| of.chosen()) else {
            return div().into_any_element();
        };
        let groups = self.state.read(cx).lineup().groups(&chosen.agent, &[]);
        let group = groups.iter().find(|group| group.id == self.group);
        let group = group.or(groups.first());
        let rail = self.rail(&groups, &chosen, palette, window, cx);
        let rail = self
            .providers
            .with_thumb("providers", rail, palette)
            .flex_none()
            .w(px(196.0))
            .h(px(HEIGHT));
        let list = self.list(group, &chosen, palette, window, cx);
        let efforts = self.efforts(&groups, &chosen, palette, window, cx);
        let card = self.card.get();
        let place = self.button.clone();
        let whole = window.viewport_size();
        let hangs = self.hangs;
        let down = if hangs == Hangs::Under { 14.0 } else { -14.0 };
        let coming = Animation::new(COMES).with_easing(curve(EASE_OUT));
        div()
            .id("model-picker")
            .track_focus(&self.focus)
            .role(Role::Menu)
            .occlude()
            .absolute()
            .rounded(px(12.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![cast(
                gpui::black().opacity(0.45),
                [0.0, down],
                36.0,
                0.0,
            )])
            .flex()
            .on_mouse_down_out(cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !place.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(rail)
            .child(list)
            .child(efforts)
            .with_animation("in", coming, move |picker, time| {
                let below = px(4.0 * (1.0 - time));
                let picker = picker.opacity(time);
                if hangs == Hangs::Under {
                    let picker = picker.right(whole.width - card.right());
                    return picker.top(card.bottom() + APART + below);
                }
                let picker = picker.left(card.left());
                picker.bottom(whole.height - card.top() + APART - below)
            })
            .into_any_element()
    }
}
