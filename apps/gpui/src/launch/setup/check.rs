//! How those stand that the user picked, and what is left to do about them
//! (`ScanWidget`).

use fleetify_host::agent_setup::SignIns;
use fleetify_host::first_setup::sign_in_of;
use fleetify_viewmodel::first_setup::{Asks, Chat, Does, Mark, Message, Offered, Row, Stand};
use fleetify_viewmodel::settings::sign_in::Phase;
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, Entity, FontWeight, Hsla, Role, SharedString,
    Task, Window,
};
use gpui_base::input::{Escape, InputEvent, InputState};
use tokio::sync::watch;

use fleetify_client::protocol::LoginKind;

use super::kit::{
    action, field_box, go_on, lit, panel, pill, placed, quiet, solid, unlit, words, Shape, RED,
};
use super::Parts;
use crate::assets::{mono, Icon};
use crate::settings::providers::kit::{redrawn_by, secret, typed};
use crate::settings::providers::sign_in::{
    CommandSignIn, KeyForm, KeyFormNeeds, KeyTaken, SignInPanel,
};
use crate::state::open_page;
use crate::theme::{hsla, palette, Palette};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::text::{label, paragraph};

const PYTHON: &str = "https://www.python.org/downloads/";
/// Where Ollama runs unless it is told otherwise.
const OLLAMA: &str = "http://localhost:11434";
/// What shows of a key that nobody can say more of.
const MASKED: &str = "•••••••";

/// Whether the user has gone on from here.
fn is_past(chat: &Chat) -> bool {
    let mut said = chat.messages.iter();
    said.any(|message| {
        let Message::Said {
            asks, is_answered, ..
        } = message
        else {
            return false;
        };
        *is_answered && *asks == Some(Asks::Check)
    })
}

pub struct Check {
    parts: Parts,
    chat: watch::Receiver<Chat>,
    rows: Vec<Entity<OneRow>>,
}

impl Check {
    pub fn new(parts: Parts, cx: &mut Context<Self>) -> Self {
        let chat = parts.setup.chat();
        let picked: Vec<_> = chat.borrow().rows.iter().map(|row| row.of).collect();
        let rows = picked.into_iter();
        let rows = rows.map(|of| cx.new(|cx| OneRow::new(parts.clone(), of, cx)));
        Self {
            rows: rows.collect(),
            parts,
            chat,
        }
    }
}

impl Render for Check {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const GOES_ON: Shape = Shape {
            height: 28.0,
            x: 14.0,
            radius: 6.0,
            gap: 6.0,
            size: 12.0,
        };
        let palette = palette(window, cx);
        let is_past = is_past(&self.chat.borrow());
        let foot = (!is_past).then(|| {
            let button = go_on(GOES_ON, 12.0, lit(palette), window, cx);
            div()
                .flex()
                .justify_end()
                .pt(px(10.0))
                .px(px(8.0))
                .pb(px(4.0))
                .child(button.on_click(cx.listener(|this, _, _, _| this.parts.setup.go_on())))
        });
        placed(
            panel()
                .p(px(4.0))
                .children(self.rows.clone())
                .children(foot),
        )
    }
}

/// The fields that are open under a row.
struct Entry {
    /// The key, or Ollama's address.
    text: Entity<InputState>,
    /// The account that the key goes with.
    account: Option<Entity<InputState>>,
    is_saving: bool,
    error: Option<SharedString>,
}

impl Entry {
    /// What is typed, if all is there.
    fn typed(&self, cx: &App) -> Option<(String, Option<String>)> {
        let text = typed(&self.text, cx);
        let account = self.account.as_ref().map(|account| typed(account, cx));
        let is_whole = !text.is_empty() && account.as_ref().is_none_or(|id| !id.is_empty());
        is_whole.then_some((text, account))
    }
}

struct OneRow {
    parts: Parts,
    of: &'static Offered,
    chat: watch::Receiver<Chat>,
    row: Option<Row>,
    does: Does,
    is_past: bool,
    sign_ins: watch::Receiver<SignIns>,
    panel: Option<Entity<SignInPanel>>,
    entry: Option<Entry>,
    key_form: Option<Entity<KeyForm>>,
    in_terminal: Option<Entity<CommandSignIn>>,
    /// The key as it may be shown, once it was asked for.
    preview: Option<SharedString>,
    previewing: Option<Task<()>>,
    _follows: [Task<()>; 2],
}

impl OneRow {
    fn new(parts: Parts, of: &'static Offered, cx: &mut Context<Self>) -> Self {
        let mut chat = parts.setup.chat();
        let sign_ins = parts.agent_setup.sign_ins();
        let follows = cx.spawn({
            let mut chat = chat.clone();
            async move |this, cx| {
                while chat.changed().await.is_ok() {
                    if this.update(cx, Self::follow).is_err() {
                        return;
                    }
                }
            }
        });
        chat.mark_changed();
        let mut this = Self {
            _follows: [follows, redrawn_by(sign_ins.clone(), cx)],
            parts,
            of,
            chat,
            row: None,
            does: Does::Nothing,
            is_past: false,
            sign_ins,
            panel: None,
            entry: None,
            key_form: None,
            in_terminal: None,
            preview: None,
            previewing: None,
        };
        this.follow(cx);
        this
    }

    /// Takes how the row stands now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let (row, does, is_past) = {
            let chat = self.chat.borrow();
            let row = chat.rows.iter().find(|row| row.of == self.of).cloned();
            let does = row.as_ref().map_or(Does::Nothing, |row| chat.does(row));
            (row, does, is_past(&chat))
        };
        if (&row, does, is_past) == (&self.row, self.does, self.is_past) {
            return;
        }
        (self.row, self.does, self.is_past) = (row, does, is_past);
        if is_past || !matches!(does, Does::SignIn(_)) {
            self.key_form = None;
            self.in_terminal = None;
        }
        if is_past {
            self.entry = None;
        }
        if does == (Does::Key { has_key: true }) && self.preview.is_none() {
            self.look_at_key(cx);
        }
        cx.notify();
    }

    fn look_at_key(&mut self, cx: &mut Context<Self>) {
        if self.previewing.is_some() {
            return;
        }
        let preview = self.parts.setup.key_preview(self.of);
        let preview = self.parts.runtime.spawn(preview);
        self.previewing = Some(cx.spawn(async move |this, cx| {
            let preview = preview.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                this.previewing = None;
                this.preview = Some(preview.unwrap_or_else(|| MASKED.to_owned()).into());
                cx.notify();
            });
        }));
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_address = matches!(self.does, Does::Address { .. });
        let text = if is_address {
            let text = field::field(OLLAMA, window, cx);
            text.update(cx, |text, cx| {
                text.set_value(OLLAMA, window, cx);
                let end = OLLAMA.len();
                text.set_selected_range(end..end, cx);
            });
            text
        } else {
            secret(self.of.key_hint(), window, cx)
        };
        let wants_account = !is_address && self.of.wants_account();
        let account = wants_account.then(|| field::field("Account ID", window, cx));
        for field in [Some(&text), account.as_ref()].into_iter().flatten() {
            cx.subscribe_in(field, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save(window, cx);
                }
                cx.notify();
            })
            .detach();
        }
        if account.is_none() {
            text.update(cx, |text, cx| text.focus(window, cx));
        }
        self.entry = Some(Entry {
            text,
            account,
            is_saving: false,
            error: None,
        });
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.entry.as_ref().is_some_and(|entry| !entry.is_saving) {
            self.entry = None;
            cx.notify();
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry.as_mut().filter(|entry| !entry.is_saving) else {
            return;
        };
        let Some((text, account)) = entry.typed(cx) else {
            return;
        };
        entry.is_saving = true;
        entry.error = None;
        cx.notify();
        let (setup, runtime) = (&self.parts.setup, &self.parts.runtime);
        let saved = if matches!(self.does, Does::Address { .. }) {
            runtime.spawn(setup.save_address(self.of, text))
        } else {
            runtime.spawn(setup.save_key(self.of, text, account))
        };
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            let saved = saved.unwrap_or_else(|_| Err("Save failed".to_owned()));
            let _ = this.update_in(cx, |this, window, cx| {
                match (saved, &mut this.entry) {
                    (Ok(()), _) => {
                        this.entry = None;
                        this.preview = None;
                        if matches!(this.does, Does::Key { .. }) {
                            this.look_at_key(cx);
                        }
                    }
                    (Err(why), Some(entry)) => {
                        entry.is_saving = false;
                        entry.error = Some(why.into());
                        entry.text.update(cx, |text, cx| text.focus(window, cx));
                    }
                    (Err(_), None) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Signs the user in, or opens or closes what that takes.
    fn sign_in(&mut self, by: LoginKind, window: &mut Window, cx: &mut Context<Self>) {
        let name = SharedString::from(self.of.name);
        let agent_setup = self.parts.agent_setup.clone();
        match by {
            LoginKind::ProviderKey if self.key_form.is_some() => self.key_form = None,
            LoginKind::Command if self.in_terminal.is_some() => self.in_terminal = None,
            LoginKind::ProviderKey => {
                let needs = KeyFormNeeds {
                    client: self.parts.client.clone(),
                    setup: agent_setup,
                    runtime: self.parts.runtime.clone(),
                    overlays: self.parts.overlays.clone(),
                };
                let found = self.chat.borrow().found.clone();
                let agent = found
                    .as_ref()
                    .and_then(|found| found.agents.get(self.of.id));
                let providers = agent.map_or(&[][..], |agent| &agent.key_providers);
                let of = sign_in_of(self.of);
                let form = cx.new(|cx| KeyForm::new(needs, of, name, providers, window, cx));
                cx.subscribe(&form, |this, _, _: &KeyTaken, cx| {
                    this.key_form = None;
                    cx.notify();
                })
                .detach();
                self.key_form = Some(form);
            }
            LoginKind::Command => {
                let hint = {
                    let chat = self.chat.borrow();
                    let agents = chat.found.as_ref().map(|found| &found.agents);
                    let agent = agents.and_then(|agents| agents.get(self.of.id));
                    let hint = agent.and_then(|agent| agent.login_hint.clone());
                    hint.unwrap_or_default()
                };
                let id = self.of.id.to_owned();
                let (parts, of) = (self.parts.clone(), self.of);
                let look = move || parts.runtime.spawn(parts.setup.check_sign_in(of));
                let form = CommandSignIn::new(agent_setup, id, name, hint).checked_by(look);
                self.in_terminal = Some(cx.new(|_| form));
            }
            LoginKind::Browser | LoginKind::ApiKey => {
                if self.panel.is_none() {
                    let of = sign_in_of(self.of);
                    self.panel = Some(
                        cx.new(|cx| SignInPanel::new(agent_setup, of, name, window, cx).quiet()),
                    );
                }
                self.parts.setup.sign_in(self.of);
            }
        }
        cx.notify();
    }
}

/// A row's own look: today's rows for programs are a little lower.
struct Look {
    height: f32,
    x: f32,
    gap: f32,
    logo: f32,
    size: f32,
    weight: FontWeight,
}

const PROGRAM: Look = Look {
    height: 30.0,
    x: 9.0,
    gap: 9.0,
    logo: 16.0,
    size: 12.0,
    weight: FontWeight::SEMIBOLD,
};
const OTHER: Look = Look {
    height: 34.0,
    x: 10.0,
    gap: 10.0,
    logo: 13.0,
    size: 12.5,
    weight: FontWeight::MEDIUM,
};

fn line(of: &Offered, look: &Look, palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(look.gap))
        .h(px(look.height))
        .px(px(look.x))
        .child(logo(of.logo, look.logo))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(look.size))
                .line_height(relative(1.0))
                .font_weight(look.weight)
                .text_color(palette.high())
                .child(label(of.name)),
        )
}

impl OneRow {
    /// A program to install and sign in to.
    fn program(
        &self,
        row: &Row,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let sign_in = self.sign_ins.borrow().get(&sign_in_of(self.of)).cloned();
        let is_running = sign_in.as_ref().is_some_and(|sign_in| sign_in.is_running());
        let stand = if is_running {
            Stand::running("Signing in…")
        } else {
            row.stand.clone()
        };
        let does = if self.is_past || is_running {
            Does::Nothing
        } else {
            self.does
        };
        let of = self.of;
        let button = match does {
            Does::Install => Some(
                action("Install", palette, window, cx)
                    .on_click(cx.listener(move |this, _, _, _| this.parts.setup.install(of))),
            ),
            Does::SignIn(by) => Some(
                action("Sign in", palette, window, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.sign_in(by, window, cx))),
            ),
            _ => None,
        };
        // A sign-in that went through shows as the row's check.
        let shows = sign_in.is_some_and(|sign_in| {
            !matches!(sign_in.phase, Phase::Cancelled | Phase::Done) && !self.is_past
        });
        let detail = || div().pt(px(2.0)).pr(px(9.0)).pb(px(10.0)).pl(px(34.0));
        div()
            .flex()
            .flex_col()
            .child(
                line(of, &PROGRAM, palette)
                    .child(ends(6.0).children(button).child(pill(&stand, palette))),
            )
            .children(
                self.panel
                    .clone()
                    .filter(|_| shows)
                    .map(|panel| detail().child(panel)),
            )
            .children(self.key_form.clone().map(|form| detail().child(form)))
            .children(self.in_terminal.clone().map(|form| detail().child(form)))
    }

    /// The package of Python's, before it is there.
    fn package(
        &self,
        row: &Row,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let of = self.of;
        let (says, button) = match self.does {
            Does::GetPython => (
                Some("Python required"),
                Some(
                    action("Get Python", palette, window, cx)
                        .role(Role::Link)
                        .on_click(|_, _, cx| {
                            open_page(PYTHON, cx);
                        }),
                ),
            ),
            Does::SetUp => (
                None,
                Some(
                    action("Setup", palette, window, cx)
                        .on_click(cx.listener(move |this, _, _, _| this.parts.setup.install(of))),
                ),
            ),
            _ => (None, None),
        };
        let stand = says.map_or_else(|| row.stand.clone(), |says| Stand::new(Mark::Bad, says));
        line(of, &OTHER, palette).child(
            ends(6.0)
                .children(button.filter(|_| !self.is_past))
                .child(pill(&stand, palette)),
        )
    }

    /// One that wants a key.
    fn key(
        &self,
        row: &Row,
        has_key: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let opens = self.of.key_action();
        let end = ends(8.0);
        let end = match &self.entry {
            Some(entry) if entry.is_saving => {
                end.child(pill(&Stand::running("Testing key…"), palette))
            }
            Some(entry) if !entry.text.read(cx).value().is_empty() => {
                end.child(pill(&Stand::running("Awaiting save"), palette))
            }
            Some(_) => end.child(pill(&Stand::new(Mark::Open, opens), palette)),
            None if has_key => {
                let preview = self.preview.clone().unwrap_or_else(|| MASKED.into());
                let preview = div()
                    .font_family(mono(cx))
                    .text_size(px(11.0))
                    .line_height(relative(1.5))
                    .text_color(hsla(palette.theme.color.text.page_tertiary))
                    .child(label(preview).spacing(0.02));
                let edit = (!self.is_past).then(|| {
                    words("Edit Key", 11.0, palette, window, cx)
                        .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)))
                });
                end.child(preview)
                    .children(edit)
                    .child(pill(&row.stand, palette))
            }
            None if self.is_past => end.child(pill(&Stand::new(Mark::Open, opens), palette)),
            None => end.child(
                action(opens, palette, window, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.open(window, cx))),
            ),
        };
        let entry = self.entry.as_ref().filter(|entry| !entry.is_saving);
        let entry = entry.map(|entry| {
            let page = self.of.key_page().map(|page| {
                let link = words(self.of.key_page_says(), 11.0, palette, window, cx)
                    .role(Role::Link)
                    .child(icon(Icon::ExternalLink, 10.0))
                    .on_click(move |_, _, cx| {
                        open_page(page, cx);
                    });
                div().flex().child(link)
            });
            let account = entry
                .account
                .as_ref()
                .map(|account| div().flex().child(field_box(account, palette, cx)));
            self.fields(entry, 7.0, 10.0, palette, window, cx, |body| {
                body.children(page).children(account)
            })
        });
        div()
            .flex()
            .flex_col()
            .child(line(self.of, &OTHER, palette).child(end))
            .children(entry)
    }

    /// Ollama, which may run somewhere else.
    fn address(
        &self,
        row: &Row,
        is_running: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let of = self.of;
        let entry = self.entry.as_ref().filter(|_| !is_running);
        let stand = if is_running {
            Stand::ready()
        } else if entry.is_some() {
            Stand::running("Awaiting URL…")
        } else {
            row.stand.clone()
        };
        let can_change = !is_running && !self.is_past;
        let can_get = can_change && entry.is_none() && row.stand.mark == Mark::Bad;
        let get = can_get.then(|| {
            action("Download", palette, window, cx)
                .on_click(cx.listener(move |this, _, _, _| this.parts.setup.install(of)))
        });
        let says = if entry.is_some() { "Cancel" } else { "Set URL" };
        let turn = can_change.then(|| {
            action(says, palette, window, cx).on_click(cx.listener(|this, _, window, cx| {
                if this.entry.is_some() {
                    this.close(cx);
                } else {
                    this.open(window, cx);
                }
            }))
        });
        let end = ends(6.0)
            .children(get)
            .children(turn)
            .child(pill(&stand, palette));
        let fields =
            entry.map(|entry| self.fields(entry, 6.0, 8.0, palette, window, cx, |body| body));
        div()
            .flex()
            .flex_col()
            .child(line(of, &OTHER, palette).child(end))
            .children(fields)
    }

    /// The field under a row, and its buttons.
    #[expect(clippy::too_many_arguments, reason = "a drawing's measures")]
    fn fields(
        &self,
        entry: &Entry,
        gap: f32,
        below: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
        before: impl FnOnce(Div) -> Div,
    ) -> Div {
        const SHAPE: Shape = Shape {
            height: 26.0,
            x: 10.0,
            radius: 5.0,
            gap: 4.0,
            size: 11.0,
        };
        let can_save = !entry.is_saving && entry.typed(cx).is_some();
        let says = if entry.is_saving { "Saving…" } else { "Save" };
        let colors = if can_save {
            lit(palette)
        } else {
            unlit(palette)
        };
        let save = solid("Save", SHAPE, colors, window, cx)
            .child(label(says))
            .when(!can_save, |button| button.cursor_default())
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
            });
        // Ollama's row has its own.
        let cancel = matches!(self.does, Does::Key { .. }).then(|| {
            quiet("Cancel", [26.0, 10.0, 11.0], 0.10, palette, window, cx)
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
        });
        let error = entry.error.clone().map(|error| {
            div()
                .text_size(px(11.0))
                .line_height(relative(1.5))
                .text_color(Hsla::from(gpui::rgb(RED)))
                .child(paragraph(error))
        });
        let body = div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .pt(px(4.0))
            .pr(px(10.0))
            .pb(px(below))
            .pl(px(33.0))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                cx.stop_propagation();
                this.close(cx);
            }));
        before(body)
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(field_box(&entry.text, palette, cx))
                    .child(save)
                    .children(cancel),
            )
            .children(error)
    }
}

/// The end of a row.
fn ends(gap: f32) -> Div {
    div().flex().flex_none().items_center().gap(px(gap))
}

impl Render for OneRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let Some(row) = self.row.clone() else {
            return div();
        };
        if row.is_verifying {
            return line(self.of, &PROGRAM, palette).child(pill(&row.stand, palette));
        }
        window.with_id(self.of.id, |window| match self.does {
            Does::Key { has_key } => self.key(&row, has_key, palette, window, cx),
            Does::Address { is_running } => self.address(&row, is_running, palette, window, cx),
            _ if !self.of.is_program() => self.package(&row, palette, window, cx),
            _ => self.program(&row, palette, window, cx),
        })
    }
}
