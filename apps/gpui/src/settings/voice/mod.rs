//! Settings → Voice: what writes down what is said (`voice/voice-section.tsx`).

mod key;
mod kit;
mod models;

use fleetify_viewmodel::settings::voice::{Engine, Model, Models, Provider, VoicePrefs, LANGUAGES};
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, Entity, FontWeight, Role, Window,
};

use self::key::VoiceKey;
use self::kit::{choice, delete, ghost, radio, section, Shape, RED};
pub use self::models::VoiceModels;
use crate::assets::{mono, Icon};
use crate::settings::parts::line;
use crate::settings::providers::kit::words;
use crate::settings::providers::select::{self, Select};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::body::{BodyField, Look, Written};
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph};

const WIDTH: f32 = 580.0;

pub struct Voice {
    state: Entity<AppState>,
    models: Entity<VoiceModels>,
    language: Entity<Select>,
    /// One for each provider, in their order.
    keys: [Entity<VoiceKey>; 2],
    hint: Entity<BodyField>,
}

impl Voice {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        const HINT: &str = "Names or jargon to bias recognition — e.g. Fleetify, Tauri, \
                            Kubernetes…";
        const LANGUAGE: select::Shape = select::Shape {
            y: 8.0,
            before: 10.0,
            after: 30.0,
            radius: 7.0,
            size: 12.5,
            arrow: 10.0,
            mark: 14.0,
            is_mono: false,
            is_flat: false,
            is_wide: true,
        };
        let (prefs, models, runtime) = {
            let state = state.read(cx);
            let prefs = state.remembered.get().voice;
            (prefs, state.voice.clone(), state.runtime.clone())
        };
        cx.observe(&models, |_, _, cx| cx.notify()).detach();
        models.read(cx).read();

        let options = LANGUAGES.map(|(code, name)| (code.to_owned(), name.into()));
        let language = {
            let overlays = state.read(cx).overlays.clone();
            cx.new(|_| {
                Select::new(overlays, "Language", LANGUAGE, options.into()).picked(&prefs.language)
            })
        };
        cx.observe(&language, |this, language, cx| {
            if let Some(code) = language.read(cx).value().map(str::to_owned) {
                let models = this.models.read(cx).now.models.clone();
                this.change(cx, |prefs| prefs.pick_language(code, models.as_ref()));
            }
        })
        .detach();

        let look = Look {
            frame: |palette, _| {
                div()
                    .w_full()
                    // GPUI's baseline is a pixel under a browser's.
                    .pt(px(7.0))
                    .pb(px(9.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(line(palette))
                    .bg(palette.srf())
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(palette.high())
            },
            hint: Some(HINT),
            lines: 2,
            line: 18.75,
            least: 18.75,
        };
        let hint = cx.new(|cx| BodyField::new(look, window, cx));
        hint.update(cx, |hint, cx| hint.write(prefs.prompt, window, cx));
        cx.subscribe(&hint, |this, hint, _: &Written, cx| {
            let words = hint.read(cx).text(cx);
            this.change(cx, |prefs| prefs.prompt = words);
        })
        .detach();

        let keys = Provider::ALL
            .map(|provider| cx.new(|cx| VoiceKey::new(runtime.clone(), provider, window, cx)));
        Self {
            state,
            models,
            language,
            keys,
            hint,
        }
    }

    fn prefs(&self, cx: &Context<Self>) -> VoicePrefs {
        self.state.read(cx).remembered.get().voice
    }

    fn change(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut VoicePrefs)) {
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| change(&mut kept.voice));
        cx.notify();
    }

    fn engines(
        &self,
        prefs: &VoicePrefs,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const SHAPE: Shape = Shape {
            y: 9.0,
            x: 11.0,
            radius: 8.0,
            height: 19.5,
        };
        let edges = [palette.high(), line(palette)];
        let rows = Engine::ALL.map(|engine| {
            let is_picked = engine == prefs.engine;
            let (weight, color) = if is_picked {
                (FontWeight::SEMIBOLD, palette.high())
            } else {
                (FontWeight::NORMAL, palette.dim())
            };
            let mark = match engine {
                Engine::Auto => Icon::Zap,
                Engine::Broker => Icon::Cloud,
                Engine::Byok => Icon::KeyRound,
                Engine::Local => Icon::HardDrive,
            };
            let texts = div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap(px(8.0))
                .child(words(engine.name(), 13.0, palette.high()).font_weight(weight))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .text_size(px(12.0))
                        .line_height(px(19.5))
                        // On the baseline of what is before it.
                        .relative()
                        .top(px(1.0))
                        .text_color(palette.dim())
                        .child(label(engine.about()).cut()),
                );
            let mut content = vec![
                div()
                    .flex_none()
                    .text_color(color)
                    .child(icon(mark, 14.0))
                    .into_any_element(),
                texts.into_any_element(),
            ];
            content.extend(is_picked.then(|| check(13.0, palette)));
            let name = engine.name();
            choice(name, is_picked, SHAPE, edges, content, window, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    let models = this.models.read(cx).now.models.clone();
                    let language = this.prefs(cx).language;
                    let here = models.as_ref();
                    let here = here.map(|models| models.downloaded(&language));
                    let here = here.unwrap_or_default();
                    this.change(cx, |prefs| prefs.switch_to(engine, &here));
                },
            ))
        });
        let rows = group("Engine").gap(px(5.0)).children(rows);
        section("Engine", rows, palette)
    }

    fn providers(
        &self,
        picked: Provider,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const SHAPE: Shape = Shape {
            y: 11.0,
            x: 14.0,
            radius: 9.0,
            height: 22.0,
        };
        let edges = [palette.high(), line(palette)];
        let tiles = Provider::ALL.map(|provider| {
            let is_picked = provider == picked;
            let name = provider.name();
            let art = match provider {
                Provider::Groq => "groq-mark",
                Provider::OpenAi => "openai",
            };
            let mut content = vec![
                logo(art, 22.0).into_any_element(),
                words(name, 13.0, palette.high())
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .into_any_element(),
            ];
            content.extend(is_picked.then(|| check(12.0, palette)));
            choice(name, is_picked, SHAPE, edges, content, window, cx)
                .flex_1()
                .w(px(0.0))
                .min_w_0()
                .text_color(palette.high())
                .on_click(cx.listener(move |this, _, _, cx| {
                    for key in &this.keys {
                        key.update(cx, VoiceKey::stop_editing);
                    }
                    this.change(cx, |prefs| prefs.pick_provider(provider));
                }))
        });
        let tiles = group("Provider").flex_row().gap(px(8.0)).children(tiles);
        section("Provider", tiles, palette)
    }

    fn provider_models(
        &self,
        prefs: &VoicePrefs,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const SHAPE: Shape = Shape {
            y: 8.0,
            x: 11.0,
            radius: 7.0,
            height: 18.75,
        };
        let edges = [line(palette), line(palette).opacity(0.0)];
        let models = prefs.provider().models().iter().map(|(model, about)| {
            let is_picked = *model == prefs.model;
            let content = vec![
                radio(is_picked, palette).into_any_element(),
                words(*model, 12.5, palette.high())
                    .flex_1()
                    .into_any_element(),
                words(*about, 11.5, palette.dim()).into_any_element(),
            ];
            choice(model, is_picked, SHAPE, edges, content, window, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.change(cx, |prefs| prefs.model = (*model).to_owned());
                },
            ))
        });
        let models: Vec<_> = models.collect();
        let models = group("Model").gap(px(4.0)).children(models);
        section("Model", models, palette)
    }

    fn own_models(
        &self,
        prefs: &VoicePrefs,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let content = match self.models.read(cx).now.models.clone() {
            None => div().into_any_element(),
            Some(Models::Unsupported) => note(
                "This build was compiled without the local Whisper engine. Use Fleetify cloud \
                 or your own key.",
                palette,
            )
            .into_any_element(),
            Some(models) => {
                let rows: Vec<_> = models
                    .knowing(&prefs.language)
                    .map(|model| self.own_model(model.clone(), &prefs.model, palette, window, cx))
                    .collect();
                let rows = group("On-device model").gap(px(5.0)).children(rows);
                let about = models.note(&prefs.language);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(rows)
                    .children(about.map(|about| note(about, palette)))
                    .into_any_element()
            }
        };
        section("On-device model", content, palette)
    }

    /// A model for this computer: whether it is here, and what brings it.
    fn own_model(
        &self,
        model: Model,
        picked: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (progress, error) = {
            let now = &self.models.read(cx).now;
            let error = now.error(&model.id).map(str::to_owned);
            (now.progress(&model.id), error)
        };
        let has_failed = error.is_some();
        let status = |text, color| {
            words(text, 11.0, color)
                .font_family(mono(cx))
                .into_any_element()
        };
        let size = || words(format!("{} MB", model.size_mb), 11.0, palette.dim());
        let rest = if let Some(progress) = progress {
            let shown = status(progress.text(), palette.dim());
            let id = model.id.clone();
            let cancel = delete(format!("Cancel {}", model.name), window, cx)
                .gap(px(3.0))
                .child(icon(Icon::X, 9.0).stroke(2.5))
                .child(label("Cancel"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.models.read(cx).cancel(&id);
                }));
            vec![
                loader(11.0, palette.dim()).into_any_element(),
                shown,
                cancel.into_any_element(),
            ]
        } else if let Some(why) = error {
            let why = label(format!("✗ {why}")).cut();
            let shown = div()
                .flex()
                .min_w_0()
                .text_size(px(11.0))
                .text_color(gpui::rgb(RED))
                .font_family(mono(cx))
                .child(why);
            vec![shown.into_any_element()]
        } else if model.downloaded {
            vec![size().into_any_element()]
        } else {
            let id = model.id.clone();
            let download = ghost(format!("Download {}", model.name), palette, window, cx)
                .child(icon(Icon::Download, 11.0))
                .child(label("Download"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.models.read(cx).download(&id);
                }));
            vec![size().into_any_element(), download.into_any_element()]
        };
        let is_picked = model.downloaded && model.id == picked;
        // Beside an error, that is what gives way.
        let gives_way = !has_failed;
        let called = label(model.name.clone());
        let shown = [
            radio(is_picked, palette).into_any_element(),
            div()
                .flex()
                .min_w_0()
                .text_size(px(12.5))
                .text_color(palette.high())
                .child(if gives_way { called.cut() } else { called })
                .into_any_element(),
        ];
        let name = div()
            .flex()
            .flex_1()
            .when(gives_way, |name| name.min_w_0())
            .items_center()
            .gap(px(10.0));
        let name = if model.downloaded {
            let id = model.id.clone();
            let ring = format!("pick {id}");
            ringed(
                pressable(ring.clone(), model.name.clone()),
                ring,
                2.0,
                window,
                cx,
            )
            .role(Role::RadioButton)
            .aria_toggled(if is_picked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .flex_1()
            .when(gives_way, |name| name.min_w_0())
            .gap(px(10.0))
            .children(shown)
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = id.clone();
                this.change(cx, |prefs| prefs.model = id);
            }))
            .into_any_element()
        } else {
            name.children(shown).into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            // As high with a button in it as without.
            .min_h(px(42.0))
            .px(px(11.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .child(name)
            .children(rest)
            .into_any_element()
    }
}

fn check(size: f32, palette: Palette) -> AnyElement {
    div()
        .flex_none()
        .text_color(palette.high())
        .child(icon(Icon::Check, size))
        .into_any_element()
}

/// Choices under one another.
fn group(name: &'static str) -> gpui::Stateful<Div> {
    div()
        .id(name)
        .role(Role::RadioGroup)
        .aria_label(name)
        .flex()
        .flex_col()
}

fn note(text: impl Into<gpui::SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(11.5))
        .line_height(relative(1.6))
        .text_color(palette.dim())
        .child(paragraph(text).in_room_of(WIDTH - 60.0))
}

impl Render for Voice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let prefs = self.prefs(cx);
        let mut parts = vec![
            self.engines(&prefs, palette, window, cx),
            section("Language", self.language.clone(), palette),
        ];
        match prefs.engine {
            Engine::Byok => {
                let provider = prefs.provider();
                let nth = Provider::ALL.iter().position(|one| *one == provider);
                let key = self.keys[nth.unwrap_or_default()].clone();
                parts.push(self.providers(provider, palette, window, cx));
                parts.push(self.provider_models(&prefs, palette, window, cx));
                let name = format!("{} API key", provider.name());
                parts.push(section(&name, key, palette));
            }
            Engine::Local => parts.push(self.own_models(&prefs, palette, window, cx)),
            Engine::Auto | Engine::Broker => {}
        }
        parts.push(section("Vocabulary hint", self.hint.clone(), palette));
        parts.push(note(prefs.note(), palette));
        div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .max_w(px(WIDTH))
            .children(parts)
    }
}
