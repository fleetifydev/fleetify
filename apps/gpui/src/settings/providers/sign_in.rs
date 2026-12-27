//! Signing an agent in from the app (`components/cli-login/`).

use std::time::Duration;

use fleetify_client::protocol::KeyProvider;
use fleetify_client::Client;
use fleetify_desktop::providers;
use fleetify_host::agent_setup::{AgentSetup, SignIns};
use fleetify_viewmodel::settings::providers::typed_to_sign_in;
use fleetify_viewmodel::settings::sign_in::{Phase, SignIn, SignInKey};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, EventEmitter, FontWeight,
    Role, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::kit::{
    clear, plain, primary, prose, redrawn_by, secret, slim, typed, why, words, wrong, Boxed, Copied,
};
use super::select::{Select, Shape};
use crate::assets::{mono, Icon};
use crate::overlays::Overlays;
use crate::settings::parts::{filled, line};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;

const COPIED: Duration = Duration::from_millis(1500);

/// A sign-in as it goes (`cli-login-panel.tsx`). Draws nothing while there is
/// none.
pub struct SignInPanel {
    setup: AgentSetup,
    of: SignInKey,
    name: SharedString,
    sign_ins: watch::Receiver<SignIns>,
    code: Entity<InputState>,
    copied: Copied,
    /// What it is in shows how far it is.
    is_quiet: bool,
    _redrawn: Task<()>,
}

impl SignInPanel {
    pub fn new(
        setup: AgentSetup,
        of: SignInKey,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sign_ins = setup.sign_ins();
        let code = field::field("", window, cx);
        cx.subscribe_in(&code, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.submit(window, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            _redrawn: redrawn_by(sign_ins.clone(), cx),
            setup,
            of,
            name,
            sign_ins,
            code,
            copied: Copied::default(),
            is_quiet: false,
        }
    }

    /// Leaves it to what it is in to show how far it is.
    pub fn quiet(mut self) -> Self {
        self.is_quiet = true;
        self
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = typed(&self.code, cx);
        if !code.is_empty() {
            self.setup.submit(self.of.clone(), code);
            clear(&self.code, window, cx);
        }
    }

    /// What the page wants to have confirmed.
    fn code_to_confirm(
        &self,
        code: String,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = chip(code.clone(), palette, cx)
            .py(px(2.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label(code.clone()).spacing(0.08));
        let copy = copy_words(self.copied.is_on(), palette, window, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                this.copied
                    .copy(code.clone(), COPIED, |this| &mut this.copied, cx);
            },
        ));
        row(palette)
            .gap(px(10.0))
            .child(words("Confirm this code:", 11.5, palette.dim()))
            .child(shown)
            .child(copy)
    }

    /// Where the code goes that the page shows.
    fn code_to_paste(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let can_submit = !typed(&self.code, cx).is_empty();
        let look = Boxed {
            radius: 6.0,
            y: 5.0,
            x: 8.0,
            size: 12.0,
            is_flat: true,
            ..Boxed::FIELD
        };
        let field = look.show(&self.code, palette, window, cx).w(px(240.0));
        let submit = slim("Submit", palette, can_submit, window, cx)
            .when(!can_submit, |button| button.opacity(0.5))
            .child(label("Submit"))
            .when(can_submit, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            });
        let says = "If the page shows a code, paste it here:";
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(words(says, 11.5, palette.dim()))
            .child(div().flex().gap(px(6.0)).child(field).child(submit))
    }

    fn running(
        &self,
        sign_in: SignIn,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_waiting = sign_in.phase == Phase::Waiting;
        let says = match sign_in.phase {
            Phase::Starting => "Starting sign-in…",
            Phase::Checking => "Checking the sign-in…",
            _ => "Finish signing in in your browser.",
        };
        let asked = sign_in.asked;
        let url = asked.url.filter(|_| is_waiting).map(|url| {
            let says = "Browser didn’t open? Open the sign-in page";
            ringed(pressable("page", says), "page", 2.0, window, cx)
                .role(Role::Link)
                .gap(px(5.0))
                .text_size(px(12.0))
                .text_color(palette.med())
                .child(underlined(says, palette))
                .child(icon(Icon::ExternalLink, 11.0))
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let code = asked.code.filter(|_| is_waiting);
        let code = code.map(|code| self.code_to_confirm(code, palette, window, cx));
        let paste = (asked.wants_code && is_waiting).then(|| {
            if sign_in.code_sent {
                words("Code sent — finishing…", 11.5, palette.dim())
            } else {
                self.code_to_paste(palette, window, cx)
            }
        });
        let error = sign_in.error.filter(|_| is_waiting);
        let cancel = (sign_in.phase != Phase::Checking).then(|| {
            plain("Cancel", palette, window, cx)
                .child(label("Cancel"))
                .on_click(cx.listener(|this, _, _, _| {
                    this.setup.cancel(&this.of);
                }))
        });
        let how_far = (!self.is_quiet).then(|| {
            row(palette)
                .child(loader(12.0, palette.med()))
                .child(label(says))
        });
        panel()
            .children(how_far)
            .children(url)
            .children(code)
            .children(paste)
            .children(error.map(|error| wrong(error, 11.5)))
            .children(cancel)
    }
}

impl Render for SignInPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let Some(sign_in) = self.sign_ins.borrow().get(&self.of).cloned() else {
            return div();
        };
        match sign_in.phase {
            Phase::Done => {
                let who = sign_in.asked.signed_in_as;
                let who = who.map(|who| format!(" as {who}")).unwrap_or_default();
                row(palette)
                    .text_color(palette.low())
                    .child(icon(Icon::Check, 12.0))
                    .child(label(format!("Signed in to {}{who}", self.name)))
            }
            Phase::Failed | Phase::Cancelled => {
                let says = if sign_in.phase == Phase::Cancelled {
                    "Sign-in cancelled.".to_owned()
                } else {
                    let otherwise = || "The sign-in failed.".to_owned();
                    sign_in.error.unwrap_or_else(otherwise)
                };
                let again = slim("Try again", palette, true, window, cx)
                    .child(icon(Icon::RotateCw, 11.0))
                    .child(label("Try again"))
                    .on_click(cx.listener(|this, _, _, _| {
                        this.setup.sign_in(this.of.clone());
                    }));
                let mark = icon(Icon::CircleAlert, 12.0);
                let says = prose(says, 12.0, palette.med()).min_w_0();
                panel()
                    .child(
                        row(palette)
                            .max_w_full()
                            .items_start()
                            .child(div().flex_none().mt(px(2.0)).child(mark))
                            .child(says.line_height(relative(1.45))),
                    )
                    .child(again)
            }
            _ => self.running(sign_in, palette, window, cx),
        }
    }
}

fn panel() -> Div {
    div().flex().flex_col().items_start().gap(px(7.0))
}

fn row(palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .text_size(px(12.0))
        .line_height(relative(1.45))
        .text_color(palette.med())
}

/// Words with a line under them, 2 px from their baseline.
fn underlined(says: &'static str, palette: Palette) -> Div {
    div().relative().flex().child(label(says)).child(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(1.0))
            .h(px(1.0))
            .bg(palette.med()),
    )
}

/// A code or a command in a box of its own.
fn chip(name: impl Into<SharedString>, palette: Palette, cx: &App) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(name.into()))
        .flex()
        .min_w_0()
        .px(px(8.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(line(palette))
        .bg(filled(palette))
        .font_family(mono(cx))
        .text_color(palette.high())
}

/// "Copy", or for a moment "Copied".
fn copy_words(
    is_copied: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (mark, says) = if is_copied {
        (Icon::Check, "Copied")
    } else {
        (Icon::Copy, "Copy")
    };
    plain("Copy", palette, window, cx)
        .child(icon(mark, 11.0))
        .child(label(says))
}

/// How to sign an agent in that does it in its own terminal app
/// (`command-sign-in.tsx`).
pub struct CommandSignIn {
    setup: AgentSetup,
    agent: String,
    name: SharedString,
    command: String,
    copied: Copied,
    /// Looks whether the user is signed in, where all agents aren't looked for.
    check: Option<Check>,
    checking: Option<Task<()>>,
    is_still_out: bool,
}

type Check = Box<dyn Fn() -> JoinHandle<bool>>;

impl CommandSignIn {
    pub fn new(setup: AgentSetup, agent: String, name: SharedString, command: String) -> Self {
        Self {
            setup,
            agent,
            name,
            command,
            copied: Copied::default(),
            check: None,
            checking: None,
            is_still_out: false,
        }
    }

    /// Has it look with `check`, and say so if the user isn't signed in.
    pub fn checked_by(mut self, check: impl Fn() -> JoinHandle<bool> + 'static) -> Self {
        self.check = Some(Box::new(check));
        self
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(check) = &self.check else {
            self.setup.look(true);
            return;
        };
        let checked = check();
        self.checking = Some(cx.spawn(async move |this, cx| {
            let is_signed_in = checked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.checking = None;
                this.is_still_out = !is_signed_in;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for CommandSignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let is_checking = match &self.check {
            Some(_) => self.checking.is_some(),
            None => self.setup.scan().borrow().is_running,
        };
        let plain_look = Look::default;
        let says = format!(
            "{} signs in inside its own terminal app. Run this in a terminal",
            self.name
        );
        let mut says = vec![(SharedString::from(says), plain_look())];
        if let Some(typed) = typed_to_sign_in(&self.agent) {
            says.push((", then type ".into(), plain_look()));
            let look = Look {
                color: Some(palette.med()),
                family: Some(mono(cx)),
                ..Look::default()
            };
            says.push((typed.into(), look));
        }
        says.push((":".into(), plain_look()));
        let still_out = (self.is_still_out && !is_checking).then(|| {
            let says = format!(
                "{} still isn’t signed in. Finish in the terminal, then check again.",
                self.name
            );
            prose(says, 11.5, palette.dim()).line_height(relative(1.5))
        });
        let command = self.command.clone();
        let shown = chip("command", palette, cx)
            .py(px(3.0))
            .text_size(px(12.0))
            .child(label(command.clone()).cut());
        let copy = copy_words(self.copied.is_on(), palette, window, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                this.copied
                    .copy(command.clone(), COPIED, |this| &mut this.copied, cx);
            },
        ));
        let mark = if is_checking {
            loader(11.0, palette.med()).into_any_element()
        } else {
            icon(Icon::RotateCw, 11.0).into_any_element()
        };
        let again = "I’ve signed in — check again";
        let check = slim(again, palette, !is_checking, window, cx)
            .gap(px(6.0))
            .child(mark)
            .child(label(again))
            .when(!is_checking, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.look(cx)))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.5))
                    .text_color(palette.dim())
                    .child(rich(says)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(shown)
                    .child(copy),
            )
            .child(div().flex().child(check))
            .children(still_out)
    }
}

/// An agent was signed in with a key.
pub struct KeyTaken;

/// What a [`KeyForm`] works with.
pub struct KeyFormNeeds {
    pub client: Client,
    pub setup: AgentSetup,
    pub runtime: Handle,
    pub overlays: Entity<Overlays>,
}

impl KeyFormNeeds {
    pub fn of(state: &Entity<AppState>, cx: &App) -> Self {
        let state = state.read(cx);
        Self {
            client: state.client.clone(),
            setup: state.setup.clone(),
            runtime: state.runtime.clone(),
            overlays: state.overlays.clone(),
        }
    }
}

/// Takes the key of a provider that an agent is to use
/// (`provider-key-form.tsx`).
pub struct KeyForm {
    needs: KeyFormNeeds,
    of: SignInKey,
    name: SharedString,
    provider: Entity<Select>,
    key: Entity<InputState>,
    is_busy: bool,
    error: Option<SharedString>,
}

impl EventEmitter<KeyTaken> for KeyForm {}

impl KeyForm {
    pub fn new(
        needs: KeyFormNeeds,
        of: SignInKey,
        name: SharedString,
        providers: &[KeyProvider],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shape = Shape {
            y: 6.0,
            before: 9.0,
            after: 26.0,
            radius: 6.0,
            size: 12.0,
            arrow: 8.0,
            mark: 12.0,
            is_mono: false,
            is_flat: true,
            is_wide: false,
        };
        let options = offered(providers);
        let overlays = needs.overlays.clone();
        let provider = cx.new(|_| Select::new(overlays, "Model provider", shape, options));
        let key = secret("API key", window, cx);
        cx.subscribe_in(&key, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => {
                this.error = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        Self {
            needs,
            of,
            name,
            provider,
            key,
            is_busy: false,
            error: None,
        }
    }

    /// The providers, as the last scan has them.
    pub fn offer(&mut self, providers: &[KeyProvider], cx: &mut Context<Self>) {
        let options = offered(providers);
        self.provider
            .update(cx, |provider, cx| provider.offer(options, cx));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = typed(&self.key, cx);
        let Some(provider) = self.provider.read(cx).value().map(str::to_owned) else {
            return;
        };
        if key.is_empty() || self.is_busy {
            return;
        }
        self.is_busy = true;
        self.error = None;
        cx.notify();
        let (client, of) = (self.needs.client.clone(), self.of.clone());
        let saved = self.needs.runtime.spawn(async move {
            let (agent, account) = (of.agent, of.account);
            let saved =
                providers::agent_add_provider_key(agent.clone(), provider, key, account.clone())
                    .await;
            if saved["ok"] != true {
                return Err(Some(saved));
            }
            // Where nobody can say, the key counts as good.
            match client.agent_sign_in(&agent, account.as_deref()).await {
                Ok(now) if !now.authenticated => Err(None),
                _ => Ok(()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(saved) = saved.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match saved {
                    Ok(()) => {
                        clear(&this.key, window, cx);
                        this.needs.setup.signed_in(this.of.clone());
                        cx.emit(KeyTaken);
                    }
                    Err(Some(answer)) => {
                        let otherwise = format!("{} didn't accept the key.", this.name);
                        this.error = Some(why(&answer, &otherwise));
                    }
                    Err(None) => {
                        let error = format!(
                            "The key was saved, but {} still has no provider. Try another key.",
                            this.name
                        );
                        this.error = Some(error.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn offered(providers: &[KeyProvider]) -> Vec<(String, SharedString)> {
    let providers = providers.iter();
    providers
        .map(|provider| (provider.id.clone(), provider.label.clone().into()))
        .collect()
}

impl Render for KeyForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        if self.provider.read(cx).value().is_none() {
            let says = format!("Loading {}’s providers…", self.name);
            return words(says, 11.5, palette.dim());
        }
        let can_save = !self.is_busy && !typed(&self.key, cx).is_empty();
        let look = Boxed {
            radius: 6.0,
            y: 6.0,
            x: 9.0,
            size: 12.0,
            is_flat: true,
            ..Boxed::FIELD
        };
        let key = look.show(&self.key, palette, window, cx);
        let save = save_button(self.is_busy, can_save, palette, window, cx)
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
            });
        let says = format!(
            "Pick the model provider {} should use and paste its API key.",
            self.name
        );
        let error = self.error.clone().map(|error| {
            div()
                .flex()
                .gap(px(6.0))
                .text_color(palette.dim())
                .child(
                    div()
                        .flex_none()
                        .mt(px(1.0))
                        .child(icon(Icon::CircleAlert, 12.0)),
                )
                .child(prose(error, 11.5, palette.dim()).min_w_0())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(prose(says, 11.5, palette.dim()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(self.provider.clone())
                    .child(key.flex_1().min_w(px(180.0)))
                    .child(save),
            )
            .children(error)
    }
}

fn save_button(
    is_busy: bool,
    can_save: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let mark: AnyElement = if is_busy {
        let color = crate::theme::hsla(palette.theme.color.surface.card);
        loader(11.0, color).into_any_element()
    } else {
        icon(Icon::KeyRound, 11.0).into_any_element()
    };
    primary(
        "Save",
        [6.0, 12.0, 6.0],
        palette,
        if can_save { 1.0 } else { 0.55 },
        window,
        cx,
    )
    .gap(px(5.0))
    .child(mark)
    .child(label("Save"))
}
