//! Which of a provider's models are offered (`model-picker-checklist.tsx`).

use fleetify_client::protocol::ListedModel;
use fleetify_desktop::providers;
use fleetify_viewmodel::agents::{Agent, KnownModel, Lineup};
use fleetify_viewmodel::settings::providers::{grouped, lists_its_models, turned_over};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, FontWeight, SharedString, Window,
};
use gpui_base::input::InputState;

use super::kit::{change, grid, tick_row, title, typed, words, Boxed};
use crate::settings::parts::line;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::field;
use crate::ui::text::label;

/// From how many models on they can be searched.
const MANY: usize = 12;

/// Keeps which models of a provider are on. What was ticked shows at once, and
/// is saved one time after the other.
pub struct Ticks {
    state: Entity<AppState>,
    id: String,
    /// What the user made of it, until it is saved and the lineup says so.
    wanted: Option<Vec<String>>,
    is_saving: bool,
}

impl Ticks {
    pub fn new(state: Entity<AppState>, id: String, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| this.settle(cx)).detach();
        Self {
            state,
            id,
            wanted: None,
            is_saving: false,
        }
    }

    /// Goes by the lineup again once it has what was saved: it comes on its own.
    fn settle(&mut self, cx: &mut Context<Self>) {
        if self.wanted.is_none() || self.is_saving {
            return;
        }
        let of = |lineup: &Lineup| {
            let mut agents = lineup.agents.iter();
            let tile = agents.find(|agent| agent.spec.id == self.id);
            tile.map(|tile| tile.enabled_models.clone())
        };
        let state = self.state.read(cx);
        if of(state.lineup()) == of(&state.agents.lineup().snapshot()) {
            self.wanted = None;
            cx.notify();
        }
    }

    /// Those that are on. None for all of them.
    pub fn on(&self, tile: &Agent) -> Vec<String> {
        let kept = || tile.enabled_models.clone();
        self.wanted.clone().unwrap_or_else(kept)
    }

    pub fn set(&mut self, on: Vec<String>, cx: &mut Context<Self>) {
        self.wanted = Some(on);
        cx.notify();
        self.save(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.wanted.clone().filter(|_| !self.is_saving) else {
            return;
        };
        self.is_saving = true;
        let (id, saved) = (self.id.clone(), on.clone());
        let work = change(&self.state, cx, |host| async move {
            providers::set_enabled_models(&*host, id, on).await
        });
        cx.spawn(async move |this, cx| {
            let _ = work.await;
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                if this.wanted.as_ref() == Some(&saved) {
                    this.settle(cx);
                } else {
                    this.save(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub struct Checklist {
    state: Entity<AppState>,
    id: String,
    /// What the provider itself lists.
    listed: Option<Vec<KnownModel>>,
    is_connected: bool,
    ticks: Entity<Ticks>,
    query: Entity<InputState>,
}

impl Checklist {
    pub fn new(
        state: Entity<AppState>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = field::field("", window, cx);
        cx.observe(&query, |_, _, cx| cx.notify()).detach();
        let (its, of) = (state.clone(), id.clone());
        let ticks = cx.new(|cx| Ticks::new(its, of, cx));
        cx.observe(&ticks, |_, _, cx| cx.notify()).detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            id,
            listed: None,
            is_connected: false,
            ticks,
            query,
        }
    }

    /// The models there are: as the provider lists them, else as the catalogue
    /// does.
    pub fn models<'a>(&'a self, tile: &'a Agent) -> &'a [KnownModel] {
        self.listed.as_deref().unwrap_or(&tile.spec.default_models)
    }

    /// Asks the provider for its models once it can be reached.
    pub fn set_connected(&mut self, is_connected: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_connected, is_connected) == is_connected {
            return;
        }
        if !is_connected || !lists_its_models(&self.id) {
            return;
        }
        let state = self.state.read(cx);
        let (client, id) = (state.client.clone(), self.id.clone());
        let asked = state
            .runtime
            .spawn(async move { client.provider_models(&id, false).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(listed)) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                if !listed.models.is_empty() {
                    this.listed = Some(listed.models.into_iter().map(known).collect());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn row(
        &self,
        model: &KnownModel,
        is_on: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(model.id.clone());
        let name = SharedString::from(model.label.clone());
        let window_of = model.context_window.clone();
        let window_of = window_of.map(|size| words(size, 10.0, palette.dim()).flex_none());
        let note = model.note.as_deref().map(|note| {
            div()
                .flex()
                .flex_none()
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.dim())
                .child(label(note.to_uppercase()).spacing(0.04))
        });
        let turned = model.id.clone();
        tick_row(id, name.clone(), is_on, palette, window, cx)
            .child(div().flex().flex_1().min_w_0().child(label(name).cut()))
            .children(window_of)
            .children(note)
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&turned, cx)))
            .into_any_element()
    }

    fn turn(&self, model: &str, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let agents = &state.lineup().agents;
        let Some(tile) = agents.iter().find(|tile| tile.spec.id == self.id) else {
            return;
        };
        let on = self.ticks.read(cx).on(tile);
        let on = turned_over(&on, self.models(tile), model);
        self.ticks.update(cx, |ticks, cx| ticks.set(on, cx));
    }

    fn list(
        &self,
        models: &[KnownModel],
        on: &[String],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let query = if models.len() > MANY {
            typed(&self.query, cx)
        } else {
            String::new()
        };
        let groups = grouped(models, &query);
        if groups.is_empty() {
            let says = format!("No models match “{query}”.");
            return words(says, 12.0, palette.dim()).py(px(6.0));
        }
        let is_on = |model: &KnownModel| on.is_empty() || on.contains(&model.id);
        let mut list = div();
        for (name, models) in groups {
            let title = (!name.is_empty()).then(|| {
                div()
                    .flex()
                    .my(px(6.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.dim())
                    .child(label(name.to_uppercase()).spacing(0.06))
            });
            let rows = models.into_iter();
            let rows = rows.map(|model| self.row(model, is_on(model), palette, window, cx));
            let rows = grid(rows.collect());
            list = list.child(div().mb(px(12.0)).children(title).child(rows));
        }
        list
    }
}

fn known(model: ListedModel) -> KnownModel {
    KnownModel {
        id: model.id,
        label: model.label,
        context_window: model.ctx,
        note: None,
        group: None,
    }
}

impl Render for Checklist {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = &self.state.read(cx).lineup().agents;
        let Some(tile) = agents.iter().find(|tile| tile.spec.id == self.id).cloned() else {
            return div();
        };
        let models = self.models(&tile).to_vec();
        if models.is_empty() {
            return div();
        }
        let on = self.ticks.read(cx).on(&tile);
        let count = if on.is_empty() {
            models.len()
        } else {
            on.len()
        };
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .mb(px(8.0))
            .child(title("Available models in picker", palette))
            .child(words(
                format!("{count}/{} enabled", models.len()),
                11.0,
                palette.dim(),
            ));
        let search = (models.len() > MANY).then(|| {
            let hint = format!("Search {} models…", models.len());
            self.query.update(cx, |query, cx| {
                query.set_placeholder(hint, window, cx);
            });
            let look = Boxed {
                is_mono: false,
                ..Boxed::FIELD
            };
            // Padding: the margin of a group's name is not to be lost in it.
            let field = look.show(&self.query, palette, window, cx);
            div().pb(px(8.0)).child(field)
        });
        let list = self.list(&models, &on, palette, window, cx);
        div()
            .pt(px(12.0))
            .pb(px(4.0))
            .border_t_1()
            .border_color(line(palette))
            .child(head)
            .children(search)
            .child(list)
    }
}
