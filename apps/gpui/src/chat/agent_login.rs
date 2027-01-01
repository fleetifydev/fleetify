//! The card that signs an agent in, whose turn stopped because it isn't signed
//! in.

use std::time::{Duration, Instant};

use fleetify_host::agent_setup::SignIns;
use fleetify_host::provider_changes::save_sdk_key;
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::agent_sign_in::{
    agent_name, done, sign_in_command, title, Way, FOLDS_MS, GEMINI_KEYS, HOLDS_MS,
};
use fleetify_viewmodel::chat::CliLogin;
use fleetify_viewmodel::settings::sign_in::{Phase, SignInKey};
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, Entity, FontWeight, MouseButton, Role,
    SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use tokio::sync::watch;

use crate::assets::Icon;
use crate::settings::parts::line;
use crate::settings::providers::kit::{
    change, clear, primary, prose, redrawn_by, secret, typed, Boxed,
};
use crate::settings::providers::sign_in::{CommandSignIn, KeyForm, KeyFormNeeds, SignInPanel};
use crate::state::{open_page, AppState};
use crate::theme::{curve, palette, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::text::{label, paragraph};

const HOLDS: Duration = Duration::from_millis(HOLDS_MS);
const FOLDS: Duration = Duration::from_millis(FOLDS_MS);
/// Higher than the card gets once the user is signed in, as it folds.
const FOLDS_FROM: f32 = 120.0;
/// The room above and below it, and within it.
const AROUND: f32 = 6.0;
const ABOVE: f32 = 11.0;
const GREEN: u32 = 0x30_d1_58;

pub struct AgentLogin {
    state: Entity<AppState>,
    card: CliLogin,
    name: SharedString,
    way: SignsIn,
    sign_ins: watch::Receiver<SignIns>,
    /// It was seen while it waited. One that is done as it comes into sight
    /// doesn't show.
    was_waiting: bool,
    /// When the user was signed in.
    done_at: Option<Instant>,
    folds: Task<()>,
    _redrawn: [Task<()>; 2],
}

/// What the card has for the way that the agent is signed in.
enum SignsIn {
    Browser(Entity<SignInPanel>),
    Provider(Entity<KeyForm>),
    Gemini(Entity<GeminiKey>),
    Terminal(Entity<CommandSignIn>),
}

impl AgentLogin {
    /// The card in the message `message`. It has the agent sign in by itself: the
    /// user asked it something.
    pub fn new(
        state: Entity<AppState>,
        card: CliLogin,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = state.read(cx);
        let (setup, runtime) = (now.setup.clone(), now.runtime.clone());
        let name = SharedString::from(agent_name(&card.provider, now.lineup()));
        let command = sign_in_command(&card.provider, now.lineup(), &setup.scan().borrow());
        let was_waiting = !card.signed_in;
        let has_scan = {
            let scan = setup.scan();
            let scan = scan.borrow();
            scan.agents.is_some()
        };
        if was_waiting && !has_scan {
            setup.look(false);
        }
        let of = card.key();
        let way = match card.way() {
            Way::Browser => {
                if was_waiting {
                    setup.sign_in_for(message, of.clone());
                }
                let (setup, name) = (setup.clone(), name.clone());
                SignsIn::Browser(cx.new(|cx| SignInPanel::new(setup, of, name, window, cx)))
            }
            Way::ProviderKey => {
                let (needs, name) = (KeyFormNeeds::of(&state, cx), name.clone());
                SignsIn::Provider(cx.new(|cx| KeyForm::new(needs, of, name, &[], window, cx)))
            }
            Way::GeminiKey => {
                let (state, name) = (state.clone(), name.clone());
                SignsIn::Gemini(cx.new(|cx| GeminiKey::new(state, name, window, cx)))
            }
            Way::Terminal => {
                let looks = setup.clone();
                let look = move || {
                    let (setup, of) = (looks.clone(), of.clone());
                    runtime.spawn(async move { setup.look_at(of).await })
                };
                let agent = card.provider.clone();
                let form = CommandSignIn::new(setup.clone(), agent, name.clone(), command)
                    .with_button("I’ve signed in — send it again")
                    .checked_by(look);
                SignsIn::Terminal(cx.new(|_| form))
            }
        };
        let sign_ins = setup.sign_ins();
        Self {
            _redrawn: [
                redrawn_by(sign_ins.clone(), cx),
                redrawn_by(setup.scan(), cx),
            ],
            state,
            card,
            name,
            way,
            sign_ins,
            was_waiting,
            done_at: None,
            folds: Task::ready(()),
        }
    }

    /// Takes the card as it is now, and gives how much of it is still there. None
    /// once it went away.
    pub fn show(
        &mut self,
        card: &CliLogin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<f32> {
        if self.card != *card {
            self.card.clone_from(card);
        }
        if !self.card.goes_on() {
            self.done_at = None;
            return Some(1.0);
        }
        if !self.was_waiting {
            return None;
        }
        let since = *self.done_at.get_or_insert_with(|| {
            self.folds = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOLDS).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            });
            Instant::now()
        });
        let Some(folding) = since.elapsed().checked_sub(HOLDS) else {
            return Some(1.0);
        };
        if folding >= FOLDS || cx.reduce_motion() {
            return None;
        }
        window.request_animation_frame();
        Some(1.0 - curve(easing::EASE)(folding.as_secs_f32() / FOLDS.as_secs_f32()))
    }

    /// The room above and below the card, of which this `part` is there.
    pub fn around(part: f32) -> f32 {
        AROUND * part
    }

    fn head(&self, says: String, palette: Palette) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(logo(self.card.provider.clone(), 15.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(sizes::S13))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(paragraph(says)),
            )
    }

    /// The user is signed in. The card says so while the message goes out, and
    /// folds away then. One without a message stays.
    fn signed_in(&self, palette: Palette, cx: &App) -> Div {
        let green = gpui::rgb(GREEN);
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .rounded_full()
            .bg(gpui::Hsla::from(green).opacity(0.18))
            .text_color(green)
            .child(icon(Icon::Check, 11.0).stroke(2.4));
        let folding = self.done_at.and_then(|at| at.elapsed().checked_sub(HOLDS));
        let folding = folding.filter(|_| !cx.reduce_motion());
        let head = self
            .head(done(&self.name, self.card.goes_on()), palette)
            .child(div().flex_1())
            .child(mark);
        let Some(folding) = folding else {
            return card(palette).child(head);
        };
        let time = (folding.as_secs_f32() / FOLDS.as_secs_f32()).min(1.0);
        let part = 1.0 - curve(easing::EASE)(time);
        card(palette)
            .overflow_hidden()
            .max_h(px(FOLDS_FROM * part))
            .py(px(ABOVE * part))
            .opacity(part)
            .child(head)
    }

    /// The agent's own login, or the button that starts it again.
    fn in_browser(
        &self,
        panel: &Entity<SignInPanel>,
        phase: Option<Phase>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let whole = div().flex().flex_col().items_start().gap(px(9.0));
        if phase.is_none() {
            let says = format!("Sign in to {}", self.name);
            let start = primary(says.clone(), [5.0, 11.0, 6.0], palette, 1.0, window, cx)
                .child(icon(Icon::LogIn, 11.0))
                .child(label(says))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.read(cx).setup.sign_in(this.card.key());
                }));
            return whole.child(start);
        }
        let more = (phase == Some(Phase::Failed)).then(|| {
            let says = "You can also sign in from Settings → Providers.";
            aside(says, palette)
        });
        whole.child(panel.clone()).children(more)
    }
}

impl Render for AgentLogin {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        if self.card.signed_in {
            return self.signed_in(palette, cx);
        }
        let key: SignInKey = self.card.key();
        let phase = self.sign_ins.borrow().get(&key).map(|its| its.phase);
        let said = self.card.said().filter(|_| phase != Some(Phase::Failed));
        let said = said.map(|said| aside(format!("{} said: “{said}”", self.name), palette));
        let way = match &self.way {
            SignsIn::Browser(panel) => self.in_browser(panel, phase, palette, window, cx),
            SignsIn::Provider(form) => {
                // They come with the scan.
                let scan = self.state.read(cx).setup.scan();
                let found = scan.borrow().of(&self.card.provider).cloned();
                if let Some(found) = found {
                    form.update(cx, |form, cx| form.offer(&found.key_providers, cx));
                }
                div().child(form.clone())
            }
            SignsIn::Gemini(form) => div().child(form.clone()),
            SignsIn::Terminal(form) => {
                let now = self.state.read(cx);
                let scan = now.setup.scan();
                let command = sign_in_command(&self.card.provider, now.lineup(), &scan.borrow());
                form.update(cx, |form, cx| form.offer(command, cx));
                div().child(form.clone())
            }
        };
        card(palette)
            // A press in here selects nothing of the chat.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(self.head(title(self.card.way(), &self.name), palette))
            .children(said)
            .child(way)
    }
}

fn card(palette: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(9.0))
        .max_w(px(520.0))
        .px(px(13.0))
        .py(px(ABOVE))
        .rounded(px(10.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
}

fn aside(says: impl Into<SharedString>, palette: Palette) -> Div {
    prose(says, 11.5, palette.dim()).line_height(relative(1.5))
}

/// Takes a Gemini API key, and keeps it where the settings do.
struct GeminiKey {
    state: Entity<AppState>,
    name: SharedString,
    key: Entity<InputState>,
    is_busy: bool,
    error: Option<String>,
}

impl GeminiKey {
    fn new(
        state: Entity<AppState>,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = secret("AIza…", window, cx);
        cx.subscribe_in(&key, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save(window, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            state,
            name,
            key,
            is_busy: false,
            error: None,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = typed(&self.key, cx);
        if key.is_empty() || self.is_busy {
            return;
        }
        self.is_busy = true;
        self.error = None;
        cx.notify();
        let setup = self.state.read(cx).setup.clone();
        let saved = change(&self.state, cx, |host| async move {
            save_sdk_key(&*host, &setup, key).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match saved {
                    Ok(()) => clear(&this.key, window, cx),
                    Err(why) => this.error = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for GeminiKey {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const SAVES: &str = "Save and continue";
        const FROM: &str = "Get a key from Google AI Studio";
        let palette = palette(window, cx);
        let can_save = !self.is_busy && !typed(&self.key, cx).is_empty();
        let look = Boxed {
            radius: 6.0,
            y: 6.0,
            x: 9.0,
            size: 12.0,
            is_flat: true,
            ..Boxed::FIELD
        };
        let field = look.show(&self.key, palette, window, cx).flex_1();
        let shown = if can_save { 1.0 } else { 0.55 };
        let save = primary(SAVES, [5.0, 11.0, 6.0], palette, shown, window, cx)
            .child(icon(Icon::KeyRound, 11.0))
            .child(label(SAVES))
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
            });
        let page = ringed(pressable("keys", FROM), "keys", 2.0, window, cx)
            .role(Role::Link)
            .flex_none()
            .gap(px(6.0))
            .text_size(px(sizes::S12))
            .text_color(palette.med())
            .child(label(FROM))
            .child(icon(Icon::ExternalLink, 11.0))
            .on_click(|_, _, cx| {
                open_page(GEMINI_KEYS, cx);
            });
        let error = self.error.as_ref();
        let error =
            error.map(|why| aside(format!("{why} {} needs a valid key.", self.name), palette));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.0))
            .child(div().w_full().flex().gap(px(8.0)).child(field).child(save))
            .child(page)
            .children(error)
    }
}
