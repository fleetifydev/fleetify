//! An agent that runs as a program: installing it, signing it in, and whether
//! it is offered (`agents/agent-card.tsx`, `agents/antigravity-sdk-setup.tsx`).

use std::time::Duration;

use fleetify_client::protocol::{AccountKind, LoginKind, ScannedAgent};
use fleetify_desktop::{installers, providers};
use fleetify_host::agent_setup::SignIns;
use fleetify_viewmodel::agents::Agent;
use fleetify_viewmodel::settings::providers::{agent_standing, Scan};
use fleetify_viewmodel::settings::sign_in::{Phase, SignIn, SignInKey};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, FontWeight, Hsla, SharedString, Task,
    Window,
};
use gpui_base::input::{InputEvent, InputState};
use tokio::sync::watch;

use super::accounts::{Accounts, AccountsChanged, Login};
use super::kit::{
    card, change, clear, command, default_row, ghost, link, primary, prose, redrawn_by, secret,
    title, typed, why, words, wrong, Boxed, Copied, Header, HeaderSwitch, KEY_STORE, LINK,
};
use super::sign_in::{CommandSignIn, KeyForm, KeyFormNeeds, SignInPanel};
use crate::assets::{mono, Icon};
use crate::settings::parts::{button, line, Tone, Tones, RED};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;

/// The agent that is a Python package, and is signed in with a key.
const SDK: &str = "antigravity-sdk";
const AI_STUDIO: &str = "https://aistudio.google.com/apikey";
const PYTHON: &str = "https://www.python.org/downloads/";
const COPIED: Duration = Duration::from_millis(1400);
/// How long a saved key settles before the agent is looked at again.
const SETTLES: Duration = Duration::from_millis(250);
/// The most of an error that shows, in characters.
const ERROR: usize = 80;

/// The Python of this computer.
struct Python {
    installed: bool,
    version: SharedString,
}

pub struct AgentCard {
    state: Entity<AppState>,
    id: String,
    is_open: bool,
    scan: watch::Receiver<Scan>,
    sign_ins: watch::Receiver<SignIns>,
    install_copied: Copied,
    login_copied: Copied,
    is_installing: bool,
    install_error: Option<SharedString>,
    python: Option<Python>,
    /// The key of [`SDK`].
    key: Entity<InputState>,
    is_saving: bool,
    key_error: Option<SharedString>,
    replaces_key: bool,
    accounts: Option<Entity<Accounts>>,
    panel: Entity<SignInPanel>,
    key_form: Option<Entity<KeyForm>>,
    in_terminal: Option<Entity<CommandSignIn>>,
    _redrawn: [Task<()>; 2],
}

impl AgentCard {
    pub fn new(
        state: Entity<AppState>,
        agent: &Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let setup = state.read(cx).setup.clone();
        let (scan, sign_ins) = (setup.scan(), setup.sign_ins());
        let key = secret("AIza…", window, cx);
        cx.subscribe_in(&key, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save_key(window, cx),
            InputEvent::Change => {
                this.key_error = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let of = SignInKey::new(&agent.spec.id, None);
        let name = SharedString::from(agent.spec.display_name.clone());
        let setup = state.read(cx).setup.clone();
        Self {
            _redrawn: [
                redrawn_by(scan.clone(), cx),
                redrawn_by(sign_ins.clone(), cx),
            ],
            panel: cx.new(|cx| SignInPanel::new(setup, of, name, window, cx)),
            state,
            id: agent.spec.id.clone(),
            is_open: false,
            scan,
            sign_ins,
            install_copied: Copied::default(),
            login_copied: Copied::default(),
            is_installing: false,
            install_error: None,
            python: None,
            key,
            is_saving: false,
            key_error: None,
            replaces_key: false,
            accounts: None,
            key_form: None,
            in_terminal: None,
        }
    }

    fn key(&self) -> SignInKey {
        SignInKey::new(&self.id, None)
    }

    fn turn(&mut self, cx: &mut Context<Self>) {
        self.is_open = !self.is_open;
        if self.is_open && self.id == SDK {
            self.look_for_python(cx);
        }
        if !self.is_open {
            // What was typed or read goes with it.
            self.accounts = None;
            self.key_form = None;
            self.in_terminal = None;
        }
        cx.notify();
    }

    fn look_for_python(&self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let asked = state.runtime.spawn(installers::check_python_runtime());
        cx.spawn(async move |this, cx| {
            let Ok(found) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                let version = found["version"].as_str().unwrap_or_default();
                this.python = Some(Python {
                    installed: found["installed"] == true,
                    version: version.to_owned().into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        if self.is_installing {
            return;
        }
        self.is_installing = true;
        self.install_error = None;
        cx.notify();
        let state = self.state.read(cx);
        let (setup, id) = (state.setup.clone(), self.id.clone());
        let installed = state.runtime.spawn(async move {
            let answer = installers::install_provider(id).await;
            // Also when nobody looks at this card any more.
            setup.look(true);
            answer
        });
        cx.spawn(async move |this, cx| {
            let answer = installed.await;
            let _ = this.update(cx, |this, cx| {
                this.is_installing = false;
                let answer = answer.unwrap_or_default();
                if answer["success"] != true {
                    let error = why(&answer, "Install failed");
                    let line = error.lines().next().unwrap_or_default();
                    let line: String = line.chars().take(ERROR).collect();
                    this.install_error = Some(line.into());
                }
                cx.notify();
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
        self.key_error = None;
        cx.notify();
        let (setup, of) = (self.state.read(cx).setup.clone(), self.key());
        // It turns the agent on too.
        let saved = change(&self.state, cx, |host| async move {
            let answer = providers::set_key(&*host, SDK.to_owned(), key).await;
            if answer["ok"] == true {
                tokio::time::sleep(SETTLES).await;
                setup.signed_in(of);
            }
            answer
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = saved.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                if answer["ok"] == true {
                    this.replaces_key = false;
                    clear(&this.key, window, cx);
                } else {
                    this.key_error = Some(why(&answer, "Key save failed."));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes what the open card has of its own ready, and brings it up to date.
    fn prepare(
        &mut self,
        agent: &Agent,
        found: &ScannedAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = SharedString::from(agent.spec.display_name.clone());
        let login = Login {
            kind: found.login_kind,
            key_providers: found.key_providers.clone(),
            is_system_above: !found.authenticated && found.login_kind.is_some(),
        };
        if let Some(accounts) = &self.accounts {
            accounts.update(cx, |accounts, cx| accounts.set_login(login, cx));
        } else {
            let (state, id, name) = (self.state.clone(), self.id.clone(), name.clone());
            let kind = AccountKind::Cli;
            let accounts = cx.new(|cx| Accounts::new(state, id, name, kind, login, window, cx));
            cx.subscribe(&accounts, |this, _, _: &AccountsChanged, cx| {
                this.state.read(cx).setup.look(true);
            })
            .detach();
            self.accounts = Some(accounts);
        }
        if found.authenticated {
            self.key_form = None;
            self.in_terminal = None;
            return;
        }
        match found.login_kind {
            Some(LoginKind::ProviderKey) => {
                let providers = &found.key_providers;
                if let Some(form) = &self.key_form {
                    form.update(cx, |form, cx| form.offer(providers, cx));
                } else {
                    let (needs, of) = (KeyFormNeeds::of(&self.state, cx), self.key());
                    let form = cx.new(|cx| KeyForm::new(needs, of, name, providers, window, cx));
                    self.key_form = Some(form);
                }
            }
            Some(LoginKind::Command) if self.in_terminal.is_none() => {
                let hint = login_hint(agent, Some(found)).unwrap_or_default();
                let (setup, id) = (self.state.read(cx).setup.clone(), self.id.clone());
                self.in_terminal = Some(cx.new(|_| CommandSignIn::new(setup, id, name, hint)));
            }
            _ => {}
        }
    }

    fn python_first(palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let red: Hsla = gpui::rgb(RED).into();
        let wanted = div()
            .flex()
            .py(px(4.0))
            .px(px(8.0))
            .rounded_full()
            .bg(red.opacity(0.12))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(red)
            .child(label("⚠ Python required"));
        let says = "The Antigravity SDK runs on a Python sidecar. Install Python 3.10+ first, \
                    then click Setup.";
        let tones = Tones::steady(Tone {
            text: gpui::rgb(LINK).into(),
            fill: gpui::transparent_black(),
            edge: line(palette),
        });
        let load = button("Download Python", tones, 6.0, true, window, cx)
            .role(gpui::Role::Link)
            .gap(px(6.0))
            .py(px(8.0))
            .px(px(12.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .child(label("Download Python"))
            .child(icon(Icon::ExternalLink, 11.0))
            .on_click(|_, _, cx| cx.open_url(PYTHON));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(wanted)
            .child(prose(says, 11.5, palette.dim()))
            .child(load)
    }

    fn sdk_setup(
        &self,
        python: &Python,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if !python.installed {
            return Self::python_first(palette, window, cx);
        }
        let package = Look {
            family: Some(mono(cx)),
            scale: Some(11.0 / 11.5),
            ..Look::default()
        };
        let says = rich(vec![
            (
                format!("Python {} detected. Setup installs ", python.version).into(),
                Look::default(),
            ),
            ("google-antigravity".into(), package),
            (" into your user site-packages.".into(), Look::default()),
        ]);
        let tones = Tones::steady(Tone {
            text: hsla(palette.theme.color.surface.card),
            fill: palette.fg(1.0),
            edge: gpui::transparent_black(),
        });
        let color = hsla(palette.theme.color.surface.card);
        let install = button("Setup", tones, 6.0, !self.is_installing, window, cx)
            .w_full()
            .gap(px(6.0))
            .py(px(7.0))
            .px(px(11.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .map(|button| self.installing(button, "Setup", color))
            .when(self.is_installing, |button| button.opacity(0.6))
            .when(!self.is_installing, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.install(cx)))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.dim())
                    .child(says),
            )
            .child(install)
            .children(self.install_error.clone().map(|error| wrong(error, 11.0)))
    }

    /// Fills the button that installs the agent.
    fn installing(
        &self,
        button: gpui::Stateful<Div>,
        says: &'static str,
        color: Hsla,
    ) -> gpui::Stateful<Div> {
        if self.is_installing {
            let button = button.child(loader(12.0, color));
            button.child(label("Installing…"))
        } else {
            button.child(label(says))
        }
    }

    fn install_part(
        &self,
        hint: String,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let this = cx.weak_entity();
        let text = hint.clone();
        let copy = move |_: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| {
                this.install_copied
                    .copy(text.clone(), COPIED, |this| &mut this.install_copied, cx);
            });
        };
        let is_copied = self.install_copied.is_on();
        let shown = command(
            "Copy the install command",
            hint,
            (Icon::Copy, is_copied),
            palette,
            window,
            cx,
            copy,
        );
        let color = hsla(palette.theme.color.surface.card);
        let is_free = !self.is_installing;
        let install = primary(
            "Install",
            [8.0, 14.0, 8.0],
            palette,
            if is_free { 1.0 } else { 0.6 },
            window,
            cx,
        )
        .w_full()
        .mt(px(8.0))
        .gap(px(8.0))
        .map(|button| self.installing(button, "Install", color))
        .when(is_free, |button| {
            button.on_click(cx.listener(|this, _, _, cx| this.install(cx)))
        });
        div()
            .child(title("Install", palette).mb(px(6.0)))
            .child(shown)
            .child(install)
            .children(
                self.install_error
                    .clone()
                    .map(|error| wrong(error, 11.0).mt(px(6.0))),
            )
    }

    /// Where the key of [`SDK`] goes.
    fn key_part(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let can_save = !self.is_saving && !typed(&self.key, cx).is_empty();
        let look = Boxed {
            radius: 6.0,
            y: 8.0,
            size: 12.0,
            ..Boxed::FIELD
        };
        let field = look.show(&self.key, palette, window, cx).flex_1();
        let save = primary(
            "Save",
            [8.0, 14.0, 8.0],
            palette,
            if can_save { 1.0 } else { 0.55 },
            window,
            cx,
        )
        .map(|button| {
            if self.is_saving {
                let color = hsla(palette.theme.color.surface.card);
                button.child(loader(11.0, color))
            } else {
                button.child(label("Save"))
            }
        })
        .when(can_save, |button| {
            button.on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx)))
        });
        let get = link(
            "Get a key from Google AI Studio",
            11.0,
            10.0,
            AI_STUDIO,
            window,
            cx,
        );
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .mb(px(6.0))
                    .text_color(palette.high())
                    .child(icon(Icon::KeyRound, 12.0))
                    .child(title("Gemini API key", palette)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .mb(px(6.0))
                    .child(field)
                    .child(save),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .child(get)
                    .child(words(format!("Stored in {KEY_STORE}"), 11.0, palette.dim())),
            )
            .children(
                self.key_error
                    .clone()
                    .map(|error| wrong(error, 11.0).mt(px(6.0))),
            )
    }

    fn sign_in_part(
        &self,
        agent: &Agent,
        found: &ScannedAgent,
        sign_in: Option<&SignIn>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let takes_key = found.login_kind == Some(LoginKind::ProviderKey);
        let in_terminal = found.login_kind == Some(LoginKind::Command);
        let shows = sign_in.is_some_and(|sign_in| sign_in.phase != Phase::Cancelled);
        let way: AnyElement = if takes_key {
            div().children(self.key_form.clone()).into_any_element()
        } else if in_terminal {
            div().children(self.in_terminal.clone()).into_any_element()
        } else if shows {
            self.panel.clone().into_any_element()
        } else {
            let says = format!("Sign in to {}", agent.spec.display_name);
            primary(says.clone(), [8.0, 14.0, 8.0], palette, 1.0, window, cx)
                .w_full()
                .gap(px(8.0))
                .child(icon(Icon::LogIn, 12.0))
                .child(label(says))
                .on_click(cx.listener(|this, _, _, cx| {
                    let key = this.key();
                    this.state.read(cx).setup.sign_in(key);
                }))
                .into_any_element()
        };
        let is_running = sign_in.is_some_and(SignIn::is_running);
        let hint = login_hint(agent, Some(found)).filter(|_| !is_running && !in_terminal);
        let by_hand = hint.map(|hint| {
            let this = cx.weak_entity();
            let text = hint.clone();
            let copy = move |_: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |this, cx| {
                    this.login_copied
                        .copy(text.clone(), COPIED, |this| &mut this.login_copied, cx);
                });
            };
            let is_copied = self.login_copied.is_on();
            let shown = command(
                "Copy the sign-in command",
                hint,
                (Icon::Terminal, is_copied),
                palette,
                window,
                cx,
                copy,
            );
            let says = if takes_key {
                "For other providers, run this in your own terminal:"
            } else {
                "Or run this in your own terminal:"
            };
            let after = "Fleetify checks again when you come back to this window.";
            div()
                .child(prose(says, 11.0, palette.dim()).mt(px(10.0)).mb(px(6.0)))
                .child(shown)
                .child(prose(after, 11.0, palette.dim()).mt(px(6.0)))
        });
        let says = if takes_key {
            "Connect a model provider"
        } else {
            "Sign in"
        };
        div()
            .child(title(says, palette).mb(px(8.0)))
            .child(way)
            .children(by_hand)
    }

    fn ready(
        &self,
        agent: &Agent,
        found: &ScannedAgent,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut says = vec![(
            SharedString::from(
                "Ready to use. Pick this agent from the chat composer's tool chip or the New \
                 Agent dialog.",
            ),
            Look::default(),
        )];
        let hint = login_hint(agent, Some(found)).filter(|_| !found.auth_required);
        if let Some(hint) = hint {
            let free = " Its free models need no sign-in; to add a paid provider, run ";
            says.push((free.into(), Look::default()));
            says.push((hint.into(), crate::settings::parts::code(cx)));
            says.push((" in your terminal.".into(), Look::default()));
        }
        let replace = (self.id == SDK).then(|| {
            ghost("Replace key", palette, true, window, cx)
                .text_size(px(11.0))
                .child(icon(Icon::KeyRound, 10.0))
                .child(label("Replace key"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.replaces_key = true;
                    this.key_error = None;
                    clear(&this.key, window, cx);
                    cx.notify();
                }))
        });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .text_size(px(11.5))
            .text_color(palette.low())
            .child(div().min_w_0().child(rich(says)))
            .children(replace)
    }

    fn body(
        &mut self,
        agent: &Agent,
        found: Option<&ScannedAgent>,
        sign_in: Option<&SignIn>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_sdk = self.id == SDK;
        let is_installed = found.is_some_and(|found| found.installed);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .pt(px(10.0))
            .px(px(14.0))
            .pb(px(14.0))
            .border_t_1()
            .border_color(line(palette));
        match found.filter(|found| found.installed) {
            None if is_sdk => {
                let setup = self.python.as_ref();
                let setup = setup.map(|python| self.sdk_setup(python, palette, window, cx));
                body = body.children(setup);
            }
            None => {
                let hint = hint(
                    found.and_then(|found| found.install_hint.as_ref()),
                    agent.spec.install_hint.as_ref(),
                );
                body = body.children(hint.map(|hint| self.install_part(hint, palette, window, cx)));
            }
            Some(found) => {
                if is_sdk {
                    if !found.authenticated || self.replaces_key {
                        body = body.child(self.key_part(palette, window, cx));
                    }
                } else {
                    self.prepare(agent, found, window, cx);
                    body = body.children(self.accounts.clone());
                    if !found.authenticated && found.login_kind.is_some() {
                        let part = self.sign_in_part(agent, found, sign_in, palette, window, cx);
                        body = body.child(part);
                    }
                }
                if found.authenticated && !self.replaces_key {
                    body = body.child(self.ready(agent, found, palette, window, cx));
                }
            }
        }
        let is_ready = is_installed && found.is_some_and(|found| found.authenticated);
        if agent.connected && is_ready {
            let this = cx.weak_entity();
            let make = move |_: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |this, cx| {
                    let id = this.id.clone();
                    change(&this.state, cx, |host| async move {
                        providers::set_default(&*host, id, None).await
                    });
                });
            };
            let row = default_row(agent.is_default, true, palette, window, cx, make);
            body = body.child(row.pt(px(4.0)));
        }
        let refresh = ghost("Refresh status", palette, true, window, cx)
            .child(label("Refresh status"))
            .on_click(cx.listener(|this, _, _, cx| this.state.read(cx).setup.look(true)));
        body.child(div().flex().justify_end().child(refresh))
    }
}

/// How to do something in a terminal: as the scan has it, else the catalogue.
fn hint(found: Option<&String>, known: Option<&String>) -> Option<String> {
    let some = |hint: &&String| !hint.is_empty();
    found.filter(some).or(known.filter(some)).cloned()
}

fn login_hint(agent: &Agent, found: Option<&ScannedAgent>) -> Option<String> {
    hint(
        found.and_then(|found| found.login_hint.as_ref()),
        agent.spec.login_hint.as_ref(),
    )
}

impl Render for AgentCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = &self.state.read(cx).lineup().agents;
        let Some(agent) = agents
            .iter()
            .find(|agent| agent.spec.id == self.id)
            .cloned()
        else {
            return div();
        };
        let scan = self.scan.borrow().clone();
        let sign_in = self.sign_ins.borrow().get(&self.key()).cloned();
        let this = cx.weak_entity();
        let turned = this.clone();
        let is_on = agent.connected;
        let header = Header {
            tool: self.id.clone().into(),
            name: agent.spec.display_name.clone().into(),
            about: "CLI agent".into(),
            is_default: agent.is_default,
            standing: agent_standing(&scan, &self.id, sign_in.as_ref()),
            is_open: self.is_open,
            before_arrow: 6.0,
            action: None,
            turn: std::rc::Rc::new(move |_, cx| {
                let _ = turned.update(cx, |this, cx| this.turn(cx));
            }),
            switch: Some(HeaderSwitch {
                is_on,
                dims: true,
                titles: (
                    "Enabled — uncheck to hide from picker",
                    "Disabled — toggle on to enable in Fleet",
                ),
                turn: std::rc::Rc::new(move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let id = this.id.clone();
                        change(&this.state, cx, |host| async move {
                            providers::set_enabled(&*host, id, !is_on).await
                        });
                    });
                }),
            }),
        };
        let header = header.show(palette, window, cx);
        let body = self.is_open.then(|| {
            let found = scan.of(&self.id);
            self.body(&agent, found, sign_in.as_ref(), palette, window, cx)
        });
        card(palette).child(header).children(body)
    }
}
