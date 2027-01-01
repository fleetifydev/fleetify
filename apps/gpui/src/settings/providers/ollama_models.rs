//! Models to pull into Ollama.

use std::collections::HashMap;
use std::time::Duration;

use fleetify_desktop::ollama;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::settings::ollama::{
    is_installed, listed, suggested, Pull, Pullable, Pulls,
};
use gpui::{
    div, prelude::*, px, relative, Context, Div, ElementId, Entity, EventEmitter, FontWeight, Hsla,
    SharedString, Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use gpui_base::motion::transition;
use tokio::sync::broadcast::error::RecvError;

use super::kit::{lit, prose, title, typed, words, wrong, Boxed, GREEN};
use super::select::{Select, Shape};
use crate::assets::{mono, Icon};
use crate::settings::parts::{button, line, Tones};
use crate::state::{open_page, AppState};
use crate::theme::{palette, Palette};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;

const LIBRARY: &str = "https://ollama.com/library";

/// A model came or went.
pub struct ModelsChanged;

pub struct OllamaModels {
    state: Entity<AppState>,
    base_url: Option<String>,
    installed: Vec<String>,
    offered: Vec<Pullable>,
    sizes: HashMap<String, Entity<Select>>,
    pulls: Pulls,
    /// How many times each was pulled: only the last one's end counts.
    asked: HashMap<String, u32>,
    /// Any model the user names.
    named: Entity<InputState>,
    _followed: Task<()>,
}

impl EventEmitter<ModelsChanged> for OllamaModels {}

impl OllamaModels {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let named = field::field("model:tag — e.g. llama3.3:70b", window, cx);
        cx.subscribe(&named, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let shared = state.read(cx);
        let client = shared.client.clone();
        let asked = shared
            .runtime
            .spawn(async move { client.ollama_models().await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(models)) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                if !models.is_empty() {
                    this.offer(suggested(models), cx);
                }
            });
        })
        .detach();
        let mut this = Self {
            _followed: Self::follow(&state, cx),
            state,
            base_url: None,
            installed: Vec::new(),
            offered: Vec::new(),
            sizes: HashMap::new(),
            pulls: Pulls::default(),
            asked: HashMap::new(),
            named,
        };
        this.offer(listed(), cx);
        this
    }

    /// Takes what the pulls say, also those that were started before.
    fn follow(state: &Entity<AppState>, cx: &mut Context<Self>) -> Task<()> {
        let mut said = state.read(cx).pulls.subscribe();
        cx.spawn(async move |this, cx| loop {
            let event = match said.recv().await {
                Ok(event) => event,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let told = this.update(cx, |this, cx| {
                if this.pulls.take(&event) {
                    cx.emit(ModelsChanged);
                }
                cx.notify();
            });
            if told.is_err() {
                return;
            }
        })
    }

    pub fn set(&mut self, base: Option<String>, installed: Vec<String>, cx: &mut Context<Self>) {
        self.base_url = base;
        self.installed = installed;
        cx.notify();
    }

    fn offer(&mut self, models: Vec<Pullable>, cx: &mut Context<Self>) {
        const SHAPE: Shape = Shape {
            y: 5.0,
            before: 9.0,
            after: 24.0,
            radius: 7.0,
            size: 11.5,
            arrow: 7.0,
            mark: 12.0,
            is_mono: true,
            is_flat: false,
            is_wide: false,
        };
        for model in &models {
            let sizes = model.sizes.iter();
            let sizes = sizes.map(|size| (size.clone(), SharedString::from(size.clone())));
            let sizes: Vec<_> = sizes.collect();
            if let Some(known) = self.sizes.get(&model.name) {
                known.update(cx, |known, cx| known.offer(sizes, cx));
                continue;
            }
            let overlays = self.state.read(cx).overlays.clone();
            let size = cx.new(|_| Select::new(overlays, "Size", SHAPE, sizes));
            cx.observe(&size, |_, _, cx| cx.notify()).detach();
            self.sizes.insert(model.name.clone(), size);
        }
        self.offered = models;
        cx.notify();
    }

    fn pull(&mut self, target: String, cx: &mut Context<Self>) {
        if !self.pulls.start(&target) {
            return;
        }
        cx.notify();
        let asked = self.asked.entry(target.clone()).or_default();
        *asked += 1;
        let nth = *asked;
        let state = self.state.read(cx);
        let (services, base) = (state.services.clone(), self.base_url.clone());
        let of = target.clone();
        // Answers when it is over.
        let pulled = state
            .runtime
            .spawn(async move { ollama::pull(&*services, of, base).await });
        cx.spawn(async move |this, cx| {
            let answer = pulled.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.asked.get(&target) != Some(&nth) {
                    return;
                }
                if answer["ok"] == true {
                    // What it said last may not have been heard.
                    this.pulls.end(&target);
                    cx.emit(ModelsChanged);
                } else {
                    let why = super::kit::why(&answer, "Failed to start pull");
                    this.pulls.fail(&target, why.as_ref());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel(&self, target: String, cx: &mut Context<Self>) {
        let of = target.clone();
        let runtime = &self.state.read(cx).runtime;
        let stopped = runtime.spawn(ollama::pull_cancel(of));
        cx.spawn(async move |this, cx| {
            let _ = stopped.await;
            let _ = this.update(cx, |this, cx| {
                this.pulls.end(&target);
                cx.notify();
            });
        })
        .detach();
    }

    fn delete(&mut self, target: String, cx: &mut Context<Self>) {
        // Why it didn't work the last time.
        self.pulls.errors.remove(&target);
        cx.notify();
        let state = self.state.read(cx);
        let (services, base) = (state.services.clone(), self.base_url.clone());
        let of = target.clone();
        let deleted = state
            .runtime
            .spawn(async move { ollama::delete(&*services, of, base).await });
        cx.spawn(async move |this, cx| {
            let answer = deleted.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if answer["ok"] == true {
                    cx.emit(ModelsChanged);
                } else {
                    let why = if answer["code"] == "NOT_FOUND" {
                        "Already gone".into()
                    } else {
                        super::kit::why(&answer, "Delete failed")
                    };
                    this.pulls.errors.insert(target, why.to_string());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn progress(
        &self,
        target: &str,
        pull: &Pull,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let part = (pull.percent / 100.0).clamp(0.0, 1.0) as f32;
        let grows = over(Duration::from_millis(200), easing::EASE);
        let part = transition("pulled", part, grows, window, cx);
        let bar = div()
            .flex_1()
            .h(px(5.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .child(
                div()
                    .h_full()
                    .w(relative(part))
                    .rounded(px(2.0))
                    .bg(gpui::rgb(GREEN)),
            );
        let says = format!("{} {}%", pull.status, pull.percent.round());
        let of = target.to_owned();
        let cancel = outline("Cancel", palette, window, cx)
            .child(icon(Icon::X, 11.0))
            .child(label("Cancel"))
            .on_click(cx.listener(move |this, _, _, cx| this.cancel(of.clone(), cx)));
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.0))
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .min_w(px(66.0))
                    .text_size(px(10.5))
                    .text_color(palette.dim())
                    .child(label(says).tabular()),
            )
            .child(cancel)
    }

    /// What can be done with a model now.
    fn action(
        &self,
        target: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(pull) = self.pulls.running.get(target) {
            return self.progress(target, pull, palette, window, cx);
        }
        let of = target.to_owned();
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .ml_auto();
        if !is_installed(target, &self.installed) {
            let load = download(palette, 1.0, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.pull(of.clone(), cx)));
            return row.child(load);
        }
        let green: Hsla = gpui::rgb(GREEN).into();
        let delete = outline("Delete", palette, window, cx)
            .child(icon(Icon::Trash2, 11.0))
            .child(label("Delete"))
            .on_click(cx.listener(move |this, _, _, cx| this.delete(of.clone(), cx)));
        let there = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .font_weight(FontWeight::MEDIUM)
            .child(div().flex_none().size(px(6.0)).rounded_full().bg(green))
            .child(words("Installed", 11.0, green));
        row.child(there).child(delete)
    }

    fn error(&self, target: &str) -> Option<Div> {
        let error = self.pulls.errors.get(target)?;
        Some(wrong(error.clone(), 11.0).mt(px(6.0)))
    }

    /// The name to pull a model by, in the size that is picked.
    fn target(&self, model: &Pullable, cx: &Context<Self>) -> String {
        let size = self.sizes.get(&model.name);
        let size = size.and_then(|size| size.read(cx).value());
        size.map_or_else(
            || model.name.clone(),
            |size| format!("{}:{size}", model.name),
        )
    }

    fn model(
        &self,
        model: &Pullable,
        target: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let can = model.can.iter().map(|what| {
            div()
                .flex()
                .flex_none()
                .py(px(1.0))
                .px(px(5.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(line(palette))
                .text_size(px(9.0))
                .line_height(relative(1.6))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.dim())
                .child(label(what.to_uppercase()).spacing(0.5 / 9.0))
        });
        let is_pulled = self.pulls.running.contains_key(target);
        let size = self.sizes.get(&model.name);
        let size = size.filter(|_| !model.sizes.is_empty() && !is_pulled);
        let name = words(model.name.clone(), 12.5, palette.high())
            .font_family(mono(cx))
            .font_weight(FontWeight::SEMIBOLD);
        div()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(name)
                    .children(can),
            )
            .child(prose(model.about.clone(), 11.0, palette.low()).mt(px(3.0)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .mt(px(8.0))
                    .children(size.cloned())
                    .child(self.action(target, palette, window, cx)),
            )
            .children(self.error(target))
    }

    fn rows(
        &self,
        named: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let targets = self.offered.iter().map(|model| self.target(model, cx));
        let targets: Vec<_> = targets.collect();
        let mut rows: Vec<Stateful<Div>> = Vec::new();
        let mut add = |id: String, row: Div| {
            let is_first = rows.is_empty();
            let row = row.py(px(10.0)).when(!is_first, |row| {
                row.border_t_1().border_color(line(palette))
            });
            rows.push(div().id(ElementId::Name(id.into())).child(row));
        };
        for (model, target) in self.offered.iter().zip(&targets) {
            let id = ElementId::Name(model.name.clone().into());
            let row = window.with_id(id, |window| self.model(model, target, palette, window, cx));
            add(model.name.clone(), row);
        }
        // What was asked for in another size, or by its name.
        let pulls = &self.pulls;
        let mut others: Vec<_> = pulls.running.keys().chain(pulls.errors.keys()).collect();
        others.sort_unstable();
        others.dedup();
        for target in others {
            if target == named || targets.contains(target) {
                continue;
            }
            let id = format!("other {target}");
            let name = words(target.clone(), 12.0, palette.high()).font_family(mono(cx));
            let action = window.with_id(ElementId::Name(id.clone().into()), |window| {
                self.action(target, palette, window, cx)
            });
            let row = div()
                .child(name)
                .child(div().flex().mt(px(8.0)).child(action))
                .children(self.error(target));
            add(id, row);
        }
        div().mt(px(6.0)).children(rows)
    }
}

fn shaped(button: Stateful<Div>, y: f32, x: f32) -> Stateful<Div> {
    button.gap(px(5.0)).py(px(y)).px(px(x)).text_size(px(11.5))
}

fn outline(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<OllamaModels>,
) -> Stateful<Div> {
    let outline = button(name, Tones::still(palette), 7.0, true, window, cx);
    shaped(outline, 5.0, 11.0).font_weight(FontWeight::MEDIUM)
}

fn download(
    palette: Palette,
    shown: f32,
    window: &mut Window,
    cx: &mut Context<OllamaModels>,
) -> Stateful<Div> {
    let download = button(
        "Download",
        lit(palette, shown),
        7.0,
        shown >= 1.0,
        window,
        cx,
    );
    shaped(download, 4.0, 11.0)
        .font_weight(FontWeight::SEMIBOLD)
        .child(icon(Icon::Download, 11.0))
        .child(label("Download"))
}

impl Render for OllamaModels {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let named = typed(&self.named, cx);
        let rows = self.rows(&named, palette, window, cx);
        let library = Look {
            color: Some(palette.low()),
            link: Some(0),
            ..Look::default()
        };
        let about = rich(vec![
            (
                "Pull a curated model below, or any tag from the ".into(),
                Look::default(),
            ),
            ("Ollama library".into(), library),
            (".".into(), Look::default()),
        ])
        .on_link(|_, _, cx| {
            open_page(LIBRARY, cx);
        });
        let field = Boxed::FIELD.show(&self.named, palette, window, cx).flex_1();
        let action = if named.is_empty() {
            let download = download(palette, 0.5, window, cx);
            div().flex().flex_none().child(download)
        } else {
            window.with_id("named", |window| self.action(&named, palette, window, cx))
        };
        let any = div()
            .mt(px(4.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(line(palette))
            .child(
                words("Pull any tag", 11.5, palette.med())
                    .mb(px(6.0))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                div()
                    .id("named")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(field)
                    .child(action),
            )
            .children(self.error(&named));
        div()
            .pt(px(14.0))
            .pb(px(2.0))
            .border_t_1()
            .border_color(line(palette))
            .child(title("Download a model", palette))
            .child(
                div()
                    .mt(px(3.0))
                    .text_size(px(11.0))
                    .text_color(palette.dim())
                    .child(about),
            )
            .child(rows)
            .child(any)
    }
}
