//! The accounts of an agent or a provider (`shared/accounts-manager.tsx`).

use std::collections::{HashMap, HashSet};
use std::future::Future;

use fleetify_client::protocol::{Account, AccountKind, Deleted, KeyProvider, LoginKind};
use fleetify_client::ClientError;
use fleetify_desktop::providers;
use fleetify_host::agent_setup::SignIns;
use fleetify_viewmodel::settings::providers::{account_detail, initial, is_managed};
use fleetify_viewmodel::settings::sign_in::{Phase, SignInKey, SYSTEM};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, EventEmitter, FontWeight,
    Hsla, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use tokio::sync::watch;

use super::kit::{clear, prose, secret, tag, typed, why, words, Boxed, GREEN, NOT_SAVED};
use super::sign_in::{KeyForm, KeyFormNeeds, KeyTaken, SignInPanel};
use crate::assets::Icon;
use crate::settings::parts::{button, filled, line, strong_line, Tone, Tones, RED};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::faded;
use crate::ui::dialog::Question;
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const FADES: std::time::Duration = std::time::Duration::from_millis(120);

/// Something of the accounts changed: what stands of their agent or provider
/// may have too.
pub struct AccountsChanged;

/// How the accounts of an agent sign in, as the last scan has it.
#[derive(Clone, Default, PartialEq)]
pub struct Login {
    pub kind: Option<LoginKind>,
    pub key_providers: Vec<KeyProvider>,
    /// Whether the card around the list shows the sign-in of the agent's own
    /// login itself.
    pub is_system_above: bool,
}

pub struct Accounts {
    state: Entity<AppState>,
    /// Whose they are.
    id: String,
    name: SharedString,
    kind: AccountKind,
    login: Login,
    accounts: Option<Vec<Account>>,
    /// What a new one is to be called.
    label: Entity<InputState>,
    is_adding: bool,
    busy: Option<String>,
    keys: HashMap<String, Entity<InputState>>,
    panels: HashMap<String, Entity<SignInPanel>>,
    /// The account a provider's key is typed in for.
    key_form: Option<(String, Entity<KeyForm>)>,
    sign_ins: watch::Receiver<SignIns>,
    _followed: Task<()>,
}

impl EventEmitter<AccountsChanged> for Accounts {}

impl Accounts {
    pub fn new(
        state: Entity<AppState>,
        id: String,
        name: SharedString,
        kind: AccountKind,
        login: Login,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = if kind == AccountKind::Cli {
            "Add another login (e.g. Work)"
        } else {
            "Add another account (e.g. Personal)"
        };
        let label = field::field(hint, window, cx);
        cx.subscribe_in(&label, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add(window, cx);
            }
            cx.notify();
        })
        .detach();
        let sign_ins = state.read(cx).setup.sign_ins();
        let followed = Self::follow(sign_ins.clone(), &id, window, cx);
        let this = Self {
            state,
            id,
            name,
            kind,
            login,
            accounts: None,
            label,
            is_adding: false,
            busy: None,
            keys: HashMap::new(),
            panels: HashMap::new(),
            key_form: None,
            sign_ins,
            _followed: followed,
        };
        this.load(window, cx);
        this
    }

    pub fn set_login(&mut self, login: Login, cx: &mut Context<Self>) {
        if self.login != login {
            if let Some((_, form)) = &self.key_form {
                let providers = &login.key_providers;
                form.update(cx, |form, cx| form.offer(providers, cx));
            }
            self.login = login;
            cx.notify();
        }
    }

    /// Reads the accounts again once one of them was signed in.
    fn follow(
        mut sign_ins: watch::Receiver<SignIns>,
        agent: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let agent = agent.to_owned();
        let done = move |all: &SignIns| -> HashSet<SignInKey> {
            let all = all.iter();
            all.filter(|(key, sign_in)| key.agent == agent && sign_in.phase == Phase::Done)
                .map(|(key, _)| key.clone())
                .collect()
        };
        cx.spawn_in(window, async move |this, cx| {
            let mut before = done(&sign_ins.borrow_and_update());
            while sign_ins.changed().await.is_ok() {
                let now = done(&sign_ins.borrow_and_update());
                let has_new = now.difference(&before).next().is_some();
                before = now;
                let told = this.update_in(cx, |this, window, cx| {
                    if has_new {
                        this.changed(window, cx);
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
    }

    fn load(&self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (client, id) = (state.client.clone(), self.id.clone());
        let asked = state
            .runtime
            .spawn(async move { client.accounts(&id).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(accounts) = asked.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.take(accounts, window, cx);
            });
        })
        .detach();
    }

    fn take(
        &mut self,
        accounts: Result<Vec<Account>, ClientError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let accounts = accounts.unwrap_or_else(|error| {
            tracing::warn!(%error, "the accounts couldn't be read");
            self.accounts.take().unwrap_or_default()
        });
        for account in &accounts {
            if self.kind == AccountKind::Cli {
                if !self.panels.contains_key(&account.id) {
                    let of = self.key(account);
                    let (setup, name) = (self.state.read(cx).setup.clone(), self.name.clone());
                    let panel = cx.new(|cx| SignInPanel::new(setup, of, name, window, cx));
                    self.panels.insert(account.id.clone(), panel);
                }
            } else if is_managed(account) {
                let hint = if account.authenticated {
                    "Replace key…"
                } else {
                    "API key…"
                };
                if let Some(field) = self.keys.get(&account.id) {
                    field.update(cx, |field, cx| field.set_placeholder(hint, window, cx));
                } else {
                    let field = secret(hint, window, cx);
                    self.keys.insert(account.id.clone(), field);
                }
            }
        }
        let is_there = |id: &String| accounts.iter().any(|account| account.id == *id);
        self.panels.retain(|id, _| is_there(id));
        self.keys.retain(|id, _| is_there(id));
        self.accounts = Some(accounts);
        cx.notify();
    }

    fn changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(window, cx);
        cx.emit(AccountsChanged);
    }

    fn key(&self, account: &Account) -> SignInKey {
        let id = if account.system { SYSTEM } else { &account.id };
        SignInKey::new(&self.id, Some(id))
    }

    /// Does `work` with the account, which can't be used meanwhile, and then
    /// `then`.
    fn run<T: Send + 'static>(
        &mut self,
        account: &str,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(account.to_owned());
        cx.notify();
        let work = self.state.read(cx).runtime.spawn(work);
        cx.spawn_in(window, async move |this, cx| {
            let done = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                if let Ok(done) = done {
                    then(this, done, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = typed(&self.label, cx);
        if label.is_empty() || self.is_adding {
            return;
        }
        self.is_adding = true;
        cx.notify();
        let state = self.state.read(cx);
        let (client, id, kind) = (state.client.clone(), self.id.clone(), self.kind);
        let added = state
            .runtime
            .spawn(async move { client.add_account(&id, &label, kind).await });
        cx.spawn_in(window, async move |this, cx| {
            let added = added.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_adding = false;
                match added {
                    Ok(Ok(account)) => {
                        clear(&this.label, window, cx);
                        this.start(&account, window, cx);
                    }
                    Ok(Err(error)) => {
                        let title = "Couldn't add the account".to_owned();
                        this.tell(title, error.to_string(), window, cx);
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Goes on with a new account: it is to be signed in next.
    fn start(&mut self, account: &Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind == AccountKind::Http {
            self.changed(window, cx);
            return;
        }
        match self.login.kind {
            Some(LoginKind::Browser) => {
                let key = self.key(account);
                self.state.read(cx).setup.sign_in(key);
            }
            Some(LoginKind::ProviderKey) => self.open_key_form(account, window, cx),
            _ => {}
        }
        self.load(window, cx);
    }

    fn open_key_form(&mut self, account: &Account, window: &mut Window, cx: &mut Context<Self>) {
        let (needs, of) = (KeyFormNeeds::of(&self.state, cx), self.key(account));
        let name = self.name.clone();
        let providers = &self.login.key_providers;
        let form = cx.new(|cx| KeyForm::new(needs, of, name, providers, window, cx));
        cx.subscribe(&form, |this, _, _: &KeyTaken, cx| {
            // The sign-in that this is has the list read again.
            this.key_form = None;
            cx.notify();
        })
        .detach();
        self.key_form = Some((account.id.clone(), form));
        cx.notify();
    }

    fn sign_in(&mut self, account: &Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.login.kind != Some(LoginKind::ProviderKey) {
            let key = self.key(account);
            self.state.read(cx).setup.sign_in(key);
        } else if matches!(&self.key_form, Some((of, _)) if *of == account.id) {
            self.key_form = None;
            cx.notify();
        } else {
            self.open_key_form(account, window, cx);
        }
    }

    fn ask(
        &self,
        question: Question,
        agreed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let answer = move |_: SharedString, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| agreed(this, window, cx));
        };
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| {
            overlays.ask(question, answer, window, cx);
        });
    }

    /// Says that something went wrong.
    fn tell(
        &self,
        title: String,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| {
            overlays.tell(title, message, window, cx);
        });
    }

    fn make_main(&mut self, account: &Account, window: &mut Window, cx: &mut Context<Self>) {
        let id = account.id.clone();
        if self.kind == AccountKind::Http || account.authenticated {
            self.set_main(id, window, cx);
            return;
        }
        let question = Question {
            title: format!(
                "\"{}\" isn't signed in. Make it the main account anyway?",
                account.label
            )
            .into(),
            message: Some("New sessions will ask you to sign in first.".into()),
            agree: "Set main".into(),
            ..Question::default()
        };
        let agreed = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.set_main(id, window, cx);
        };
        self.ask(question, agreed, window, cx);
    }

    fn set_main(&mut self, account: String, window: &mut Window, cx: &mut Context<Self>) {
        let (client, of, id) = (
            self.state.read(cx).client.clone(),
            self.id.clone(),
            account.clone(),
        );
        let work = async move { client.set_main_account(&of, &id).await };
        let then = |this: &mut Self,
                    set: Result<(), ClientError>,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            if let Err(error) = set {
                tracing::warn!(%error, "the main account couldn't be set");
            }
            this.changed(window, cx);
        };
        self.run(&account, work, then, window, cx);
    }

    fn remove(
        &mut self,
        account: Account,
        anyway: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state.read(cx);
        let (client, services) = (state.client.clone(), state.services.clone());
        let (of, id, kind) = (self.id.clone(), account.id.clone(), self.kind);
        let work = async move {
            let deleted = client.delete_account(&of, &id, anyway).await;
            if matches!(deleted, Ok(Deleted::Gone)) && kind == AccountKind::Http {
                providers::delete_account_key(&*services, of, id).await;
            }
            deleted
        };
        let id = account.id.clone();
        let then = move |this: &mut Self,
                         deleted: Result<Deleted, ClientError>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            match deleted {
                Ok(Deleted::Gone) => this.changed(window, cx),
                Ok(Deleted::InUse(sessions)) => {
                    let question = Question {
                        title: format!("{sessions} session(s) still use \"{}\".", account.label)
                            .into(),
                        message: Some("Delete anyway and fall them back to System?".into()),
                        agree: "Delete".into(),
                        is_destructive: true,
                        ..Question::default()
                    };
                    let agreed =
                        move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                            this.remove(account, true, window, cx);
                        };
                    this.ask(question, agreed, window, cx);
                }
                Err(error) => {
                    let title = format!("Couldn't delete \"{}\"", account.label);
                    this.tell(title, error.to_string(), window, cx);
                    this.changed(window, cx);
                }
            }
        };
        self.run(&id, work, then, window, cx);
    }

    fn save_key(&mut self, account: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.keys.get(&account).cloned() else {
            return;
        };
        let key = typed(&field, cx);
        if key.is_empty() || self.busy.as_ref() == Some(&account) {
            return;
        }
        let services = self.state.read(cx).services.clone();
        let (of, id) = (self.id.clone(), account.clone());
        let work = async move { providers::set_account_key(&*services, of, id, key).await };
        let then = move |this: &mut Self,
                         answer: serde_json::Value,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            if answer["ok"] == true {
                clear(&field, window, cx);
                this.changed(window, cx);
            } else {
                let title = "Couldn't save the key".to_owned();
                this.tell(title, why(&answer, NOT_SAVED), window, cx);
            }
        };
        self.run(&account, work, then, window, cx);
    }

    /// The letter and the state of an account, on the color `behind`.
    fn avatar(account: &Account, is_signing: bool, behind: Hsla, palette: Palette) -> Div {
        // It fades as a whole: what lies on the letter's circle doesn't let it
        // through.
        let shown = if account.authenticated { 1.0 } else { 0.55 };
        let faded = |color: Hsla| behind.blend(color.opacity(shown));
        let card = faded(hsla(palette.theme.color.surface.card));
        let mark: AnyElement = if is_signing {
            div()
                .absolute()
                .right(px(-2.0))
                .bottom(px(-2.0))
                .rounded_full()
                .bg(card)
                .child(loader(10.0, faded(palette.med())))
                .into_any_element()
        } else {
            let color: Hsla = if account.authenticated {
                gpui::rgb(GREEN).into()
            } else {
                faded(palette.ghost())
            };
            div()
                .absolute()
                .right(px(-1.0))
                .bottom(px(-1.0))
                .size(px(8.0))
                .rounded_full()
                .border_2()
                .border_color(card)
                .bg(color)
                .into_any_element()
        };
        let letter = div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded_full()
            .bg(filled(palette))
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.med())
            .opacity(shown)
            .child(label(initial(&account.label)));
        div().relative().flex_none().child(letter).child(mark)
    }

    fn actions(
        &self,
        account: &Account,
        is_signing: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_free = self.busy.as_ref() != Some(&account.id);
        let mut actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .ml_auto();
        if let Some(field) = self.keys.get(&account.id) {
            let look = Boxed {
                y: 5.0,
                x: 9.0,
                size: 12.0,
                is_mono: false,
                is_flat: true,
                is_lit: true,
                ..Boxed::FIELD
            };
            let id = account.id.clone();
            let save = action("Save", false, is_free, palette, window, cx)
                .map(|button| {
                    if is_free {
                        button.child(label("Save"))
                    } else {
                        button.child(loader(12.0, palette.dim()))
                    }
                })
                .when(is_free, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.save_key(id.clone(), window, cx);
                    }))
                });
            let field = look.show(field, palette, window, cx).w(px(150.0));
            actions = actions.child(field).child(save);
        }
        let can_sign_in = self.kind == AccountKind::Cli
            && !matches!(self.login.kind, None | Some(LoginKind::Command))
            && !is_signing
            && !(account.system && self.login.is_system_above);
        if can_sign_in {
            let says = if account.authenticated {
                "Sign in again"
            } else {
                "Sign in"
            };
            let of = account.clone();
            let sign_in = action(says, false, true, palette, window, cx)
                .child(icon(Icon::LogIn, 13.0))
                .child(label(says))
                .on_click(cx.listener(move |this, _, window, cx| this.sign_in(&of, window, cx)));
            actions = actions.child(sign_in);
        }
        if !account.is_default {
            let of = account.clone();
            let main = action("Set main", false, is_free, palette, window, cx)
                .child(label("Set main"))
                .when(is_free, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.make_main(&of, window, cx);
                    }))
                });
            actions = actions.child(main);
        }
        if is_managed(account) {
            let of = account.clone();
            let remove = action("Remove account", true, is_free, palette, window, cx)
                .child(icon(Icon::Trash2, 13.0))
                .when(is_free, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.remove(of.clone(), false, window, cx);
                    }))
                });
            actions = actions.child(titled(remove, "Remove account"));
        }
        actions
    }

    fn row(
        &self,
        account: &Account,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let sign_in = self.sign_ins.borrow().get(&self.key(account)).cloned();
        let is_signing = sign_in.as_ref().is_some_and(|sign_in| sign_in.is_running());
        let hover = Hover::of("row", window, cx);
        let is_washed = account.is_default || hover.is_on(cx);
        let fill = palette.srf();
        let fill = fill.opacity(if is_washed { 1.0 } else { 0.0 });
        let edge = line(palette);
        let edge = edge.opacity(if account.is_default { 1.0 } else { 0.0 });
        let fill = faded("fill", fill, FADES, window, cx);
        let edge = faded("edge", edge, FADES, window, cx);
        let behind = hsla(palette.theme.color.surface.card).blend(fill);
        let name = div()
            .flex()
            .min_w_0()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label(account.label.clone()).cut());
        let texts = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(7.0))
                    .child(name)
                    .children(account.is_default.then(|| tag("Main"))),
            )
            .children(
                account_detail(account, is_signing).map(|says| words(says, 11.0, palette.dim())),
            );
        let row = div()
            .id("row")
            .flex()
            .items_center()
            .gap(px(11.0))
            .py(px(8.0))
            .px(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .on_hover(hover.listen())
            .child(Self::avatar(account, is_signing, behind, palette))
            .child(texts)
            .child(self.actions(account, is_signing, palette, window, cx));
        let is_above = account.system && self.login.is_system_above;
        let is_shown = sign_in.is_some_and(|sign_in| sign_in.phase != Phase::Cancelled);
        let below: Option<AnyElement> = match (&self.key_form, self.login.kind) {
            _ if is_above => None,
            (_, Some(LoginKind::Browser)) if is_shown => {
                let panel = self.panels.get(&account.id);
                panel.map(|panel| panel.clone().into_any_element())
            }
            (Some((of, form)), Some(LoginKind::ProviderKey)) if *of == account.id => {
                Some(form.clone().into_any_element())
            }
            _ => None,
        };
        let below = below.map(|below| {
            div()
                .pt(px(2.0))
                .pr(px(10.0))
                .pb(px(8.0))
                .pl(px(49.0))
                .child(below)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(row)
            .children(below)
    }

    fn adding(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.kind == AccountKind::Cli && self.login.kind == Some(LoginKind::Command) {
            let says = format!(
                "{} signs in inside its own terminal, so Fleetify uses its one login (System).",
                self.name
            );
            return prose(says, 11.5, palette.dim()).line_height(relative(1.5));
        }
        let look = Boxed {
            radius: 8.0,
            x: 11.0,
            is_mono: false,
            is_flat: true,
            is_lit: true,
            ..Boxed::FIELD
        };
        let can_add = !self.is_adding && !typed(&self.label, cx).is_empty();
        let tone = |fill| Tone {
            text: palette.high(),
            fill,
            edge: line(palette),
        };
        let tones = Tones {
            rest: tone(filled(palette)),
            hovered: tone(strong_line(palette)),
        };
        let mark: AnyElement = if self.is_adding {
            loader(12.0, palette.high()).into_any_element()
        } else {
            icon(Icon::Plus, 13.0).into_any_element()
        };
        let add = shaped(button("Add", tones, 7.0, can_add, window, cx), can_add)
            .child(mark)
            .child(label("Add"))
            .when(can_add, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
            });
        let field = look.show(&self.label, palette, window, cx);
        div()
            .flex()
            .gap(px(6.0))
            .mt(px(2.0))
            .child(field.flex_1())
            .child(add)
    }
}

fn shaped(button: Stateful<Div>, is_enabled: bool) -> Stateful<Div> {
    button
        .gap(px(5.0))
        .py(px(5.0))
        .px(px(10.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .when(!is_enabled, |button| button.opacity(0.5))
}

/// Something to do with an account (`.acct-btn`).
fn action(
    name: &'static str,
    is_danger: bool,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let clear = gpui::transparent_black();
    let red: Hsla = gpui::rgb(RED).into();
    let (text, fill) = if is_danger {
        (red, red.opacity(0.10))
    } else {
        (palette.high(), filled(palette))
    };
    let tones = Tones {
        rest: Tone {
            text: palette.dim(),
            fill: fill.opacity(0.0),
            edge: clear,
        },
        hovered: Tone {
            text,
            fill,
            edge: clear,
        },
    };
    shaped(button(name, tones, 7.0, is_enabled, window, cx), is_enabled)
}

impl Render for Accounts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let title = div()
            .flex()
            .mt(px(2.0))
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.dim())
            .child(label("ACCOUNTS").spacing(0.06));
        let list = if let Some(accounts) = &self.accounts {
            let mut list = div().flex().flex_col().gap(px(4.0));
            for account in accounts {
                let id = gpui::ElementId::Name(account.id.clone().into());
                let row =
                    window.with_id(id.clone(), |window| self.row(account, palette, window, cx));
                list = list.child(div().id(id).child(row));
            }
            list
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(loader(12.0, palette.dim()))
                .child(label("Loading…"))
        };
        let adding = self.adding(palette, window, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(title)
            .child(list)
            .child(adding)
    }
}
