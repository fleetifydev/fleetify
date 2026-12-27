//! The Ollama of this computer, or the one its address leads to
//! (`models/ollama-config-card.tsx`).

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use fleetify_desktop::{ollama, providers};
use fleetify_host::provider_health::{Health, ProviderHealth};
use fleetify_viewmodel::agents::Agent;
use fleetify_viewmodel::settings::providers::{
    bytes, ollama_standing, Installing, KeyWanted, OllamaHealth,
};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, EventEmitter, FontWeight,
    Hsla, SharedString, Task, Window,
};
use gpui_base::input::InputState;
use serde_json::Value;
use tokio::sync::watch;

use super::checklist::Ticks;
use super::kit::{
    card, change, clear, ghost, grid, primary, prose, secret, tick_row, title, typed, why, words,
    wrong, Boxed, Header, AMBER, GREEN, NOT_SAVED,
};
use super::models::KeyChanged;
use super::ollama_models::{ModelsChanged, OllamaModels};
use crate::assets::{mono, Icon};
use crate::settings::parts::{code, line};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const OLLAMA: &str = "ollama";

/// A model that is there.
#[derive(Clone)]
struct Pulled {
    name: String,
    size: Option<u64>,
}

pub struct OllamaCard {
    state: Entity<AppState>,
    health: Arc<ProviderHealth>,
    seen: watch::Receiver<Health>,
    is_open: bool,
    /// The address it answers at.
    base_url: Option<String>,
    /// How many times it was asked: only the last answer counts.
    probes: u32,
    is_probing: bool,
    models: Vec<Pulled>,
    /// The ones that are loaded.
    running: HashSet<String>,
    /// Whether it wants a key, or another one.
    wants_key: bool,
    key: Entity<InputState>,
    preview: Option<SharedString>,
    is_saving: bool,
    /// Why the key couldn't be saved.
    key_error: Option<SharedString>,
    ticks: Entity<Ticks>,
    browser: Option<Entity<OllamaModels>>,
    _followed: Task<()>,
}

impl EventEmitter<KeyChanged> for OllamaCard {}

impl OllamaCard {
    pub fn new(
        state: Entity<AppState>,
        health: Arc<ProviderHealth>,
        tile: &Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let key = secret("", window, cx);
        cx.observe(&key, |_, _, cx| cx.notify()).detach();
        let (its, id) = (state.clone(), tile.spec.id.clone());
        let ticks = cx.new(|_| Ticks::new(its, id));
        cx.observe(&ticks, |_, _, cx| cx.notify()).detach();
        let seen = health.health();
        let is_open = opens(&seen.borrow().ollama);
        let mut this = Self {
            _followed: Self::follow(seen.clone(), cx),
            is_open,
            state,
            health,
            seen,
            base_url: None,
            probes: 0,
            is_probing: false,
            models: Vec::new(),
            running: HashSet::new(),
            wants_key: false,
            key,
            preview: None,
            is_saving: false,
            key_error: None,
            ticks,
            browser: None,
        };
        this.probe(cx);
        this.look_at_key(cx);
        this
    }

    /// Opens the card, and looks for models, as the health becomes another.
    fn follow(mut seen: watch::Receiver<Health>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let kind = |health: &Health| std::mem::discriminant(&health.ollama);
            let mut before = kind(&seen.borrow_and_update());
            while seen.changed().await.is_ok() {
                let (now, opens) = {
                    let health = seen.borrow_and_update();
                    (kind(&health), opens(&health.ollama))
                };
                let is_other = std::mem::replace(&mut before, now) != now;
                let told = this.update(cx, |this, cx| {
                    if is_other {
                        this.is_open |= opens;
                        if !this.is_probing && this.models.is_empty() && !this.wants_key {
                            this.probe(cx);
                        }
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
    }

    /// Asks which models there are, and which are loaded.
    fn probe(&mut self, cx: &mut Context<Self>) {
        self.probes += 1;
        self.is_probing = true;
        let nth = self.probes;
        let state = self.state.read(cx);
        let (services, base) = (state.services.clone(), self.base_url.clone());
        let asked = state.runtime.spawn(async move {
            let found = ollama::probe(&*services, base).await;
            let loaded = if found["ok"] == true {
                let base = found["base_url"].as_str().map(str::to_owned);
                ollama::ps(&*services, base).await
            } else {
                Value::Null
            };
            (found, loaded)
        });
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                if this.probes == nth {
                    this.is_probing = false;
                    if let Ok((found, loaded)) = answer {
                        this.take(&found, &loaded, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn take(&mut self, found: &Value, loaded: &Value, cx: &mut Context<Self>) {
        if let Some(base) = found["base_url"].as_str() {
            self.base_url = Some(base.to_owned());
        }
        let named = |models: &Value| -> Vec<Pulled> {
            let models = models["models"].as_array().into_iter().flatten();
            let models = models.filter_map(|model| {
                let name = model["name"].as_str().filter(|name| !name.is_empty())?;
                Some(Pulled {
                    name: name.to_owned(),
                    size: model["size"].as_u64().filter(|size| *size > 0),
                })
            });
            models.collect()
        };
        self.models = named(found);
        self.running = named(loaded).into_iter().map(|model| model.name).collect();
        self.wants_key = found["code"] == "AUTH";
        self.is_open |= self.wants_key;
        self.bring_up_to_date(cx);
    }

    fn bring_up_to_date(&self, cx: &mut Context<Self>) {
        if let Some(browser) = &self.browser {
            let installed = self.models.iter().map(|model| model.name.clone());
            let (base, installed) = (self.base_url.clone(), installed.collect());
            browser.update(cx, |browser, cx| browser.set(base, installed, cx));
        }
    }

    fn look_at_key(&self, cx: &mut Context<Self>) {
        let runtime = &self.state.read(cx).runtime;
        let asked = runtime.spawn(providers::get_key_preview(OLLAMA.to_owned()));
        cx.spawn(async move |this, cx| {
            let answer = asked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if answer["ok"] == true {
                    let preview = answer["preview"].as_str();
                    this.preview = preview.map(|text| text.to_owned().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = typed(&self.key, cx);
        if key.is_empty() || self.is_saving {
            return;
        }
        self.is_saving = true;
        cx.notify();
        // It turns the provider on too.
        let saved = change(&self.state, cx, |host| async move {
            providers::set_key(&*host, OLLAMA.to_owned(), key).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = saved.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                this.key_error = None;
                if answer["ok"] == true {
                    clear(&this.key, window, cx);
                    this.look_at_key(cx);
                    // What the key opens shows at once.
                    this.probe(cx);
                } else {
                    this.key_error = Some(why(&answer, NOT_SAVED));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn key_wanted(&self) -> Option<KeyWanted> {
        self.wants_key.then(|| {
            if self.preview.is_some() {
                KeyWanted::Refused
            } else {
                KeyWanted::Missing
            }
        })
    }

    fn installing(
        &self,
        at: Installing,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let says = match at {
            Installing::Installer => "Running native installer…",
            Installing::Daemon { .. } => "Starting Ollama…",
            Installing::TimedOut { .. } => "Install didn't complete in 10 minutes",
        };
        let about = if at.in_browser() {
            "Installer opened in your browser — finish it there, we'll detect the daemon \
             automatically."
        } else {
            "Native script: curl … | sh (or irm … | iex). This may take up to 10 minutes. We'll \
             detect the daemon automatically."
        };
        let cancel = ghost("Cancel", palette, true, window, cx)
            .child(icon(Icon::X, 11.0))
            .child(label("Cancel"))
            .on_click(cx.listener(|this, _, _, _| this.health.stop_waiting()));
        let cancel = titled(
            cancel,
            "Stop waiting (the native installer may keep running in the background)",
        );
        let shown = div()
            .py(px(13.0))
            .px(px(14.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .mb(px(8.0))
                    .child(loader(14.0, palette.high()))
                    .child(words(says, 13.0, palette.high()).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(prose(about, 11.5, palette.low()).line_height(relative(1.55)))
            .child(div().flex().mt(px(10.0)).child(cancel));
        div().pt(px(14.0)).pb(px(4.0)).child(shown)
    }

    fn key_part(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let wanted = self.key_wanted();
        let hint = match (&self.preview, wanted) {
            (Some(_), _) => "Replace saved key",
            (None, Some(_)) => "Paste the key for this endpoint",
            (None, None) => "Usually not needed for local Ollama",
        };
        self.key
            .update(cx, |key, cx| key.set_placeholder(hint, window, cx));
        let after = if wanted.is_some() {
            words("· required by this endpoint", 12.0, gpui::rgb(AMBER).into())
        } else {
            words("(optional)", 12.0, palette.dim()).font_weight(FontWeight::NORMAL)
        };
        let can_save = !self.is_saving && !typed(&self.key, cx).is_empty();
        let save = primary(
            "Save",
            [6.0, 14.0, 8.0],
            palette,
            if can_save { 1.0 } else { 0.5 },
            window,
            cx,
        )
        .children(
            self.is_saving
                .then(|| loader(12.0, hsla(palette.theme.color.surface.card))),
        )
        .child(label("Save"))
        .when(can_save, |button| {
            button.on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx)))
        });
        let plain = Look::default;
        let says = match (wanted, &self.preview) {
            (Some(KeyWanted::Refused), _) => vec![(
                "The saved key was rejected (401/403). Replace it with a valid key for this \
                 endpoint."
                    .into(),
                plain(),
            )],
            (Some(KeyWanted::Missing), _) => vec![(
                "This endpoint requires an API key to connect — paste it above.".into(),
                plain(),
            )],
            (None, Some(preview)) => vec![
                ("Saved: ".into(), plain()),
                (preview.clone(), code(cx)),
                (
                    " · only needed for an authenticated remote Ollama.".into(),
                    plain(),
                ),
            ],
            (None, None) => vec![(
                "Only needed for an authenticated remote Ollama (secured LAN rig or proxy).".into(),
                plain(),
            )],
        };
        let field = Boxed::FIELD.show(&self.key, palette, window, cx);
        div()
            .py(px(12.0))
            .border_t_1()
            .border_color(line(palette))
            .child(
                div()
                    .flex()
                    .gap(px(3.3))
                    .mb(px(6.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title("API key", palette))
                    .child(after),
            )
            .child(div().flex().gap(px(6.0)).child(field.flex_1()).child(save))
            .children(
                self.key_error
                    .clone()
                    .map(|error| wrong(error, 11.0).mt(px(6.0))),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .text_size(px(11.0))
                    .text_color(palette.dim())
                    .child(rich(says)),
            )
    }

    fn model(
        &self,
        model: &Pulled,
        is_on: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = SharedString::from(model.name.clone());
        let green: Hsla = gpui::rgb(GREEN).into();
        let badge = self.running.contains(&model.name).then(|| {
            div()
                .flex()
                .flex_none()
                .py(px(1.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(green.opacity(0.30))
                .bg(green.opacity(0.14))
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(green)
                .child(label("RUNNING").spacing(0.3 / 9.5))
        });
        let size = model.size.map(bytes);
        let size = size.map(|size| words(size, 10.0, palette.dim()).flex_none());
        let turned = model.name.clone();
        tick_row(name.clone(), name.clone(), is_on, palette, window, cx)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono(cx))
                    .child(label(name).cut()),
            )
            .children(badge)
            .children(size)
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&turned, cx)))
            .into_any_element()
    }

    /// Offers a model, or no longer. Here none that is on means none.
    fn turn(&self, model: &str, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let agents = &state.lineup().agents;
        let Some(tile) = agents.iter().find(|tile| tile.spec.id == OLLAMA) else {
            return;
        };
        let mut on = self.ticks.read(cx).on(tile);
        let had = on.len();
        on.retain(|id| id != model);
        if on.len() == had {
            on.push(model.to_owned());
        }
        self.ticks.update(cx, |ticks, cx| ticks.set(on, cx));
    }

    fn found(
        &self,
        tile: &Agent,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.models.is_empty() {
            let says = "No models found — download one below.";
            let nothing = words(says, 12.0, palette.low()).py(px(8.0));
            return (!self.is_probing).then_some(nothing);
        }
        let on = self.ticks.read(cx).on(tile);
        let rows = self.models.iter();
        let rows =
            rows.map(|model| self.model(model, on.contains(&model.name), palette, window, cx));
        let rows = grid(rows.collect());
        Some(
            div()
                .pt(px(12.0))
                .pb(px(4.0))
                .border_t_1()
                .border_color(line(palette))
                .child(title("Detected models", palette).mb(px(8.0)))
                .child(rows),
        )
    }

    /// Where more models come from, there while Ollama runs.
    fn browser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<OllamaModels> {
        if let Some(browser) = &self.browser {
            return browser.clone();
        }
        let state = self.state.clone();
        let browser = cx.new(|cx| OllamaModels::new(state, window, cx));
        cx.subscribe(&browser, |this, _, _: &ModelsChanged, cx| this.probe(cx))
            .detach();
        self.browser = Some(browser.clone());
        self.bring_up_to_date(cx);
        browser
    }

    fn body(
        &mut self,
        tile: &Agent,
        health: &OllamaHealth,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut body = div()
            .px(px(14.0))
            .pb(px(14.0))
            .border_t_1()
            .border_color(line(palette));
        match health {
            OllamaHealth::Installing(at) => {
                body = body.child(self.installing(*at, palette, window, cx));
            }
            OllamaHealth::Failed(why) => {
                body = body.child(wrong(why.clone(), 12.0).pt(px(14.0)).pb(px(4.0)));
            }
            _ => {}
        }
        body = body.child(self.key_part(palette, window, cx));
        if matches!(health, OllamaHealth::Running(_)) {
            body = body
                .children(self.found(tile, palette, window, cx))
                .child(self.browser(window, cx));
        }
        body
    }
}

/// Whether there is something in the card to see at once.
fn opens(health: &OllamaHealth) -> bool {
    matches!(
        health,
        OllamaHealth::Running(_) | OllamaHealth::Installing(_)
    )
}

impl Render for OllamaCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = &self.state.read(cx).lineup().agents;
        let Some(tile) = agents.iter().find(|tile| tile.spec.id == OLLAMA).cloned() else {
            return div();
        };
        let health = self.seen.borrow().ollama.clone();
        let wanted = self.key_wanted();
        let known = tile.spec.default_base_url.as_deref();
        let url = self.base_url.as_deref().or(known).unwrap_or_default();
        let about = if let OllamaHealth::Running(count) = health {
            let count = match self.models.len() {
                0 => count,
                count => count,
            };
            let models = if count == 1 { "model" } else { "models" };
            format!("{count} {models} · {url}")
        } else {
            format!("{url} · local LLM runtime")
        };
        let install = (health == OllamaHealth::Missing && wanted.is_none()).then(|| {
            let says = "Install Ollama";
            let install = primary(says, [6.0, 14.0, 8.0], palette, 1.0, window, cx)
                .child(icon(Icon::Download, 11.0))
                .child(label(says))
                .on_click(cx.listener(|this, _, _, _| this.health.install_ollama()));
            titled(install, "Run the official Ollama installer for your OS").into_any_element()
        });
        let turned = cx.weak_entity();
        let header = Header {
            tool: OLLAMA.into(),
            name: tile.spec.display_name.clone().into(),
            about: about.into(),
            is_default: false,
            standing: ollama_standing(&health, wanted),
            is_open: self.is_open,
            before_arrow: 4.0,
            action: install,
            turn: Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = turned.update(cx, |this, cx| {
                    this.is_open = !this.is_open;
                    cx.notify();
                });
            }),
            switch: None,
        };
        let header = header.show(palette, window, cx);
        let is_open = self.is_open;
        let body = is_open.then(|| self.body(&tile, &health, palette, window, cx));
        card(palette).child(header).children(body)
    }
}
