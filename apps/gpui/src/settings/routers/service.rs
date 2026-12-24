//! A service of the page's list (`routers/router-card.tsx`): what it is for
//! and how it stands, and the form that connects it.

use std::future::Future;
use std::time::Duration;

use fleetify_desktop::routers::{connect, disconnect, get_key_preview, set_active, test_router};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::settings::providers::{Standing, Tone as Mood};
use fleetify_viewmodel::settings::routers::{Draft, Mode, Role, RoutingModel, Saving, Service};
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, Entity, Focusable, FontWeight, Hsla,
    SharedString, Stateful, Window,
};
use gpui_base::input::InputState;
use gpui_base::motion::transition;

use super::kit::{choices, mark, wrong, Choice, Looks, FADES, INK};
use crate::assets::{mono, Icon};
use crate::settings::parts::{button, filled, line, Tone, Tones};
use crate::settings::providers::kit::{clear, link, pill, prose, secret, typed, why, words, Boxed};
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const LINK: u32 = 0x60_a5_fa;
/// How much is seen of the button while it works.
const WORKING: f32 = 0.55;
/// The corners of the list, within its border.
const CORNER: f32 = 9.0;

const LOOKS: Looks = Looks {
    radii: [8.0, 5.0],
    x: 14.0,
    size: 12.0,
    spacing: 0.3 / 12.0,
};

const BOX: Boxed = Boxed {
    y: 8.0,
    is_mono: false,
    ..Boxed::FIELD
};

/// The key that is saved, as much of it as is shown.
enum SavedKey {
    /// It is being looked up.
    Asked,
    Masked(SharedString),
    None,
}

pub struct ServiceCard {
    state: Entity<AppState>,
    id: String,
    /// Whether it is the first of the list, and the last.
    place: (bool, bool),
    is_open: bool,
    /// How often it was opened: what was asked before is of no use then.
    opened: usize,
    is_connected: bool,
    saved_key: SavedKey,
    /// Whether the saved key is being replaced.
    is_replacing: bool,
    key: Entity<InputState>,
    mode: Mode,
    base_url: Entity<InputState>,
    /// The model it decides with, typed or picked.
    model: Entity<InputState>,
    /// The one that is saved, once it is known.
    saved_model: Option<String>,
    is_busy: bool,
    error: Option<SharedString>,
}

impl ServiceCard {
    pub fn new(
        state: Entity<AppState>,
        service: &Service,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        let example = match &*service.id {
            "litellm" => "http://localhost:4000",
            _ => "https://router.your-domain.example",
        };
        let base_url = field::field(example, window, cx);
        let example = service.routing_model().map_or("", |model| model.example);
        let model = field::field(example, window, cx);
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            id: service.id.clone(),
            place: (false, false),
            is_open: false,
            opened: 0,
            is_connected: service.connected,
            saved_key: SavedKey::None,
            is_replacing: false,
            key: secret("", window, cx),
            mode: service.mode(),
            base_url,
            model,
            saved_model: None,
            is_busy: false,
            error: None,
        }
    }

    pub fn set_place(&mut self, is_first: bool, is_last: bool) {
        self.place = (is_first, is_last);
    }

    fn service(&self, cx: &App) -> Option<Service> {
        let routers = self.state.read(cx).routers.as_ref()?;
        let mut services = routers.services.iter();
        services.find(|service| service.id == self.id).cloned()
    }

    /// Looks the key up of one that was connected, or left, while it is open.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.service(cx) else {
            return;
        };
        if self.is_connected != service.connected {
            self.is_connected = service.connected;
            if self.is_open {
                self.ask_for_key(window, cx);
            }
        }
    }

    fn turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What goes on ends in the form that began it.
        if self.is_busy {
            return;
        }
        if self.is_open {
            self.close(window, cx);
        } else {
            self.open(window, cx);
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.service(cx) else {
            return;
        };
        self.is_open = true;
        self.error = None;
        self.opened += 1;
        self.mode = service.mode();
        self.put_url(&service, window, cx);
        self.ask_for_key(window, cx);
        if let Some(model) = service.routing_model() {
            self.saved_model = None;
            clear(&self.model, window, cx);
            self.ask_for_model(model, window, cx);
        }
        cx.notify();
    }

    /// Closes the form, which forgets what is typed in it.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = false;
        self.is_replacing = false;
        self.error = None;
        clear(&self.key, window, cx);
        cx.notify();
    }

    fn put_url(&self, service: &Service, window: &mut Window, cx: &mut Context<Self>) {
        let url = match self.mode {
            Mode::SelfHosted => service.base_url().to_owned(),
            Mode::Managed => String::new(),
        };
        self.base_url
            .update(cx, |field, cx| field.set_value(url, window, cx));
    }

    fn focus_key(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.key.focus_handle(cx).focus(window, cx);
    }

    /// Asks how the saved key begins and ends. Without one, the field for it
    /// gets the keyboard.
    fn ask_for_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_connected {
            self.saved_key = SavedKey::None;
            self.focus_key(window, cx);
            return;
        }
        self.saved_key = SavedKey::Asked;
        let opened = self.opened;
        let asked = get_key_preview(self.id.clone());
        let asked = self.state.read(cx).runtime.spawn(asked);
        cx.spawn_in(window, async move |this, cx| {
            let answer = asked.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.is_open || this.opened != opened {
                    return;
                }
                this.saved_key = match answer["preview"].as_str() {
                    Some(preview) => SavedKey::Masked(preview.to_owned().into()),
                    None => {
                        this.focus_key(window, cx);
                        SavedKey::None
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_for_model(&mut self, model: RoutingModel, window: &mut Window, cx: &mut Context<Self>) {
        let (id, opened) = (self.id.clone(), self.opened);
        let state = self.state.read(cx);
        let client = state.client.clone();
        let asked = state
            .runtime
            .spawn(async move { client.routing_models().await });
        cx.spawn_in(window, async move |this, cx| {
            let models = match asked.await {
                Ok(Ok(models)) => models,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "the routing models can't be read");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.opened != opened {
                    return;
                }
                let saved = model.in_use(models.get(&id).map(String::as_str));
                // What was typed or picked meanwhile stays.
                if typed(&this.model, cx).is_empty() {
                    this.put_model(saved.clone(), window, cx);
                }
                this.saved_model = Some(saved);
                cx.notify();
            });
        })
        .detach();
    }

    fn put_model(&self, model: String, window: &mut Window, cx: &mut Context<Self>) {
        self.model
            .update(cx, |field, cx| field.set_value(model, window, cx));
        cx.notify();
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        self.error = None;
        if let Some(service) = self.service(cx) {
            self.put_url(&service, window, cx);
        }
        cx.notify();
    }

    fn replace_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_replacing = true;
        self.focus_key(window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.service(cx).filter(|_| !self.is_busy) else {
            return;
        };
        self.error = None;
        cx.notify();
        let draft = Draft {
            mode: self.mode,
            key: typed(&self.key, cx),
            base_url: typed(&self.base_url, cx),
            model: typed(&self.model, cx),
            saved_model: self.saved_model.clone().unwrap_or_default(),
        };
        let details = match draft.saving(&service) {
            Saving::Refused(why) => {
                self.error = Some(why.into());
                return;
            }
            Saving::NeedsKey(why) => {
                self.error = Some(why.into());
                self.replace_key(window, cx);
                return;
            }
            Saving::Nothing => return self.close(window, cx),
            Saving::Model => None,
            Saving::Connect(details) => Some(details),
        };
        let is_new = details.is_some();
        if is_new && !service.connected {
            let id = service.id.clone();
            self.state
                .update(cx, |state, _| state.unproven_routers.insert(id));
        }
        let state = self.state.read(cx);
        let first_use = state
            .routers
            .as_ref()
            .filter(|_| state.unproven_routers.contains(&service.id))
            .and_then(|routers| routers.first_use(&service));
        let (services, client) = (state.services.clone(), state.client.clone());
        // An empty one takes the saved one's place only if that was seen.
        let is_known = self.saved_model.is_some() || !draft.model.is_empty();
        let model = service.routing_model().filter(|_| is_known);
        let model = model.map(|_| draft.model);
        self.run(is_new, window, cx, async move {
            let Service { id, name, .. } = service;
            if let Some(details) = details {
                let answer = connect(&*services, id.clone(), draft.key, details).await;
                if answer["ok"] != true {
                    return Err(why(&answer, "Connection failed"));
                }
            }
            if let Some(model) = model {
                let set = client.set_routing_model(&id, &model).await;
                set.map_err(|error| error.to_string())?;
            }
            if !is_new {
                return Ok(());
            }
            // A key that is saved needn't be one that works.
            let answer = test_router(&*services, id.clone()).await;
            if answer["ok"] != true {
                let more = match answer["error"].as_str() {
                    Some(why) if !why.is_empty() => format!(": {why}"),
                    _ => ".".to_owned(),
                };
                let why = format!("Connected, but {name} didn't accept the key{more}");
                return Err(why.into());
            }
            if let Some(role) = first_use {
                set_active(&*services, role.id().to_owned(), id).await;
            }
            Ok(())
        });
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        self.error = None;
        let (services, id) = (self.state.read(cx).services.clone(), self.id.clone());
        self.run(true, window, cx, async move {
            disconnect(&*services, id).await;
            Ok(())
        });
    }

    /// Does `work` and reads the services again. The form closes, or says what
    /// went wrong. Whether the service `settles` with it: its key was accepted,
    /// or it was left.
    fn run(
        &mut self,
        settles: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl Future<Output = Result<(), SharedString>> + Send + 'static,
    ) {
        self.is_busy = true;
        cx.notify();
        let done = self.state.read(cx).runtime.spawn(work);
        let (state, id) = (self.state.clone(), self.id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let done = done
                .await
                .unwrap_or_else(|_| Err("Connection failed".into()));
            let read = state.update(cx, |state, cx| {
                if settles && done.is_ok() {
                    state.unproven_routers.remove(&id);
                }
                state.read_routers(cx)
            });
            read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match done {
                    Ok(()) => this.close(window, cx),
                    Err(why) => this.error = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn header(
        &self,
        service: &Service,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = Role::ALL.into_iter().filter(|role| service.can(*role));
        let roles = roles.map(|role| role_chip(role, service.is_used_as(role), palette));
        let named = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(7.0))
            .child(
                words(service.name.clone(), 13.5, palette.high()).font_weight(FontWeight::SEMIBOLD),
            )
            .children(roles);
        let about = service.about().summary;
        let about = said(about, palette).map(|about| about.mt(px(2.0)));
        let texts = div().flex_1().min_w_0().child(named).children(about);
        let standing = if service.is_built_in() {
            Some(words("Built in", 11.0, palette.dim()))
        } else if service.connected {
            Some(pill(&Standing::new(Mood::Good, "Connected"), palette))
        } else if service.modes.is_empty() {
            None
        } else {
            Some(pill(&Standing::new(Mood::Idle, "Needs setup"), palette))
        };
        let quarter = if self.is_open { 90.0 } else { 0.0 };
        let turns = over(Duration::from_millis(120), easing::EASE);
        let quarter = transition("arrow", quarter, turns, window, cx);
        let arrow = div()
            .text_color(palette.dim())
            .child(icon(Icon::ChevronRight, 15.0).turned(quarter));
        let can_open = !service.is_built_in();
        let state = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .children(standing)
            .children(can_open.then_some(arrow));
        let header = if can_open {
            ringed(
                pressable("header", service.name.clone()),
                "header",
                0.0,
                window,
                cx,
            )
            .aria_expanded(self.is_open)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.turn(window, cx);
            }))
        } else {
            div().id("header").flex().items_center()
        };
        header
            .gap(px(12.0))
            .text_color(palette.high())
            .child(mark(&service.id, &service.name, 22.0, palette))
            .child(texts)
            .child(state)
            .when(self.is_open, |header| header.cursor_default())
    }

    fn mode_choice(
        &self,
        service: &Service,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = "Connection mode";
        let modes = service.modes.clone();
        let all = modes.iter().map(|mode| Choice {
            id: mode.name().into(),
            name: mode.name().into(),
            mark: None,
            is_picked: *mode == self.mode,
            is_enabled: true,
        });
        let this = cx.weak_entity();
        let all = choices(
            name,
            LOOKS,
            all.collect(),
            palette,
            window,
            cx,
            move |id, window, cx| {
                if let Some(mode) = modes.iter().find(|mode| mode.name() == &**id) {
                    let _ = this.update(cx, |this, cx| this.set_mode(*mode, window, cx));
                }
            },
        );
        let about = match (self.mode, service.about().hosted_at) {
            (Mode::Managed, Some(at)) => {
                format!("Uses the hosted API at {at}. Provide your API key below.")
            }
            (Mode::Managed, None) => "Uses the hosted API. Provide your API key below.".to_owned(),
            (Mode::SelfHosted, _) => {
                "Self-hosted deployment. Provide the base URL of your instance + an API key."
                    .to_owned()
            }
        };
        part(name, palette)
            .child(all)
            .child(hint(about, 6.0, 1.5, palette))
    }

    fn model_field(
        &self,
        model: RoutingModel,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if !model.is_picked() {
            return part(model.name, palette)
                .child(boxed(&self.model, palette, window, cx))
                .child(hint(model.text, 4.0, 1.4, palette));
        }
        let picked = self.model.read(cx).value();
        let offered = model.choices(self.saved_model.as_deref().unwrap_or_default());
        let about = offered.iter().find(|choice| *choice.id == *picked);
        let about = about.map(|choice| hint(choice.text, 6.0, 1.5, palette));
        let all = offered.into_iter().map(|choice| Choice {
            is_picked: *choice.id == *picked,
            id: choice.id.into(),
            name: choice.name.into(),
            mark: None,
            is_enabled: true,
        });
        let this = cx.weak_entity();
        let all = choices(
            model.name,
            LOOKS,
            all.collect(),
            palette,
            window,
            cx,
            move |id, window, cx| {
                let _ = this.update(cx, |this, cx| this.put_model(id.to_string(), window, cx));
            },
        );
        part(model.name, palette).child(all).children(about)
    }

    fn key_field(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let saved = match &self.saved_key {
            _ if self.is_replacing => None,
            SavedKey::None => None,
            SavedKey::Asked => Some(""),
            SavedKey::Masked(preview) => Some(&**preview),
        };
        let edit = saved.is_some_and(|saved| !saved.is_empty()).then(|| {
            underlined("edit", 11.0, palette, window, cx)
                .on_click(cx.listener(|this, _, window, cx| this.replace_key(window, cx)))
        });
        let shown = match saved {
            Some(saved) => div()
                .flex()
                .py(px(BOX.y))
                .px(px(BOX.x))
                .rounded(px(BOX.radius))
                .border_1()
                .border_color(line(palette))
                .bg(filled(palette))
                .text_size(px(BOX.size))
                .text_color(palette.low())
                .font_family(mono(cx))
                .child(label(saved.to_owned()).spacing(0.5 / BOX.size)),
            None => {
                let hint = if self.is_connected {
                    "Enter a new key to rotate (or leave blank to keep)"
                } else {
                    "••••••••••••••••••••"
                };
                self.key
                    .update(cx, |key, cx| key.set_placeholder(hint, window, cx));
                boxed(&self.key, palette, window, cx)
            }
        };
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(5.0))
                    .child(name_of("API key", palette))
                    .children(edit),
            )
            .child(shown)
    }

    fn buttons(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_enabled = !self.is_busy;
        let leave = self.is_connected.then(|| {
            underlined("Disconnect", 11.5, palette, window, cx)
                .mr_auto()
                .when(is_enabled, |button| {
                    button.on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx)))
                })
        });
        let tones = Tones::steady(Tone {
            text: palette.high(),
            fill: gpui::transparent_black(),
            edge: line(palette),
        });
        let cancel = button("Cancel", tones, 7.0, is_enabled, window, cx)
            .py(px(6.0))
            .px(px(12.0))
            .text_size(px(12.5))
            .child(label("Cancel"))
            .when(is_enabled, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            });
        let behind = hsla(palette.theme.color.surface.card).blend(palette.srf());
        let shown = if is_enabled { 1.0 } else { WORKING };
        let seen = |color: Hsla| behind.blend(color.opacity(shown));
        let tones = Tones::steady(Tone {
            text: seen(gpui::rgb(INK).into()),
            fill: seen(gpui::white()),
            edge: seen(gpui::rgb(0xe5_e5_e5).into()),
        });
        let says = match (self.is_busy, self.is_connected) {
            (true, _) => "Connecting…",
            (false, true) => "Save",
            (false, false) => "Connect",
        };
        let shadow = cast(gpui::black().opacity(0.18 * shown), [0.0, 1.0], 2.0, 0.0);
        let save = button("save", tones, 7.0, is_enabled, window, cx)
            .aria_label(says)
            .py(px(7.0))
            .px(px(14.0))
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .shadow(vec![shadow])
            .child(label(says))
            .when(is_enabled, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
            });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .children(leave)
            .child(cancel)
            .child(save)
    }

    fn form(
        &self,
        service: &Service,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let about = service.about();
        let keys = about.keys_page.map(|page| {
            let link = link("Where to find your API key", 11.5, 11.0, page, window, cx);
            div()
                .flex()
                .child(link.text_color(gpui::rgb(LINK)).line_height(relative(1.5)))
        });
        let has_modes = service.modes.len() > 1;
        let modes = has_modes.then(|| self.mode_choice(service, palette, window, cx));
        let model = service.routing_model();
        let model = model.map(|model| self.model_field(model, palette, window, cx));
        let url = (self.mode == Mode::SelfHosted)
            .then(|| part("Base URL", palette).child(boxed(&self.base_url, palette, window, cx)));
        div()
            .id("form")
            .cursor_default()
            // What is pressed in here doesn't close it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .mt(px(6.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(line(palette))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(said(about.text, palette))
            .children(keys)
            .children(modes)
            .children(model)
            .children(url)
            .child(self.key_field(palette, window, cx))
            .children(self.error.clone().map(wrong))
            .child(self.buttons(palette, window, cx))
    }
}

/// What a service can do, with a check on what it does now.
fn role_chip(role: Role, is_on: bool, palette: Palette) -> Stateful<Div> {
    let (text, edge) = if is_on {
        (palette.high(), palette.high())
    } else {
        (palette.low(), line(palette))
    };
    let chip = div()
        .id(role.id())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.0))
        .py(px(1.0))
        .px(px(7.0))
        .rounded_full()
        .border_1()
        .border_color(edge)
        .text_size(px(10.5))
        .line_height(relative(1.6))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text)
        .children(is_on.then(|| icon(Icon::Check, 10.0).stroke(3.0)))
        .child(label(role.name()).spacing(0.2 / 10.5));
    if is_on {
        titled(chip, "In use")
    } else {
        chip
    }
}

/// What is said of a service, if anything is.
fn said(text: &'static str, palette: Palette) -> Option<Div> {
    let shown = || prose(text, 12.0, palette.low()).line_height(relative(1.5));
    (!text.is_empty()).then(shown)
}

/// What a field is called.
fn name_of(name: &str, palette: Palette) -> Div {
    div()
        .flex()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.low())
        .child(label(name.to_uppercase()).spacing(0.4 / 10.5))
}

/// A field under its name.
fn part(name: &str, palette: Palette) -> Div {
    div().child(name_of(name, palette).mb(px(5.0)))
}

/// What is said under a field.
fn hint(text: impl Into<SharedString>, above: f32, height: f32, palette: Palette) -> Div {
    prose(text, 11.0, palette.dim())
        .mt(px(above))
        .line_height(relative(height))
}

fn boxed(
    field: &Entity<InputState>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<ServiceCard>,
) -> Div {
    BOX.show(field, palette, window, cx).bg(filled(palette))
}

/// Words to press, with a line under them.
fn underlined(
    name: &'static str,
    size: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    ringed(pressable(name, name), name, 2.0, window, cx)
        .flex_none()
        .text_size(px(size))
        .text_color(palette.low())
        .child(label(name))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(3.0))
                .h(px(1.0))
                .bg(palette.low()),
        )
}

impl Render for ServiceCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let Some(service) = self.service(cx) else {
            return div().id("row");
        };
        let can_open = !service.is_built_in();
        let hover = Hover::of("hover", window, cx);
        let fill = if self.is_open {
            palette.srf()
        } else if can_open && hover.is_on(cx) {
            filled(palette)
        } else {
            filled(palette).opacity(0.0)
        };
        let fill = faded("fill", fill, FADES, window, cx);
        let (is_first, is_last) = self.place;
        let header = self.header(&service, palette, window, cx);
        let form = self
            .is_open
            .then(|| self.form(&service, palette, window, cx));
        div()
            .id("row")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .py(px(11.0))
            .px(px(14.0))
            .when(!is_first, |row| {
                row.border_t_1().border_color(line(palette))
            })
            .when(is_first, |row| row.rounded_t(px(CORNER)))
            .when(is_last, |row| row.rounded_b(px(CORNER)))
            .bg(fill)
            .on_hover(hover.listen())
            .when(can_open, |row| {
                row.when(!self.is_open, |row| row.cursor_pointer())
                    .on_click(cx.listener(|this, _, window, cx| this.turn(window, cx)))
            })
            .child(header)
            .children(form)
    }
}
