//! A provider that is reached with a key (`models/provider-card.tsx`).

use std::rc::Rc;

use fleetify_client::protocol::AccountKind;
use fleetify_desktop::providers;
use fleetify_host::provider_changes;
use fleetify_host::provider_health::{Health, ProviderHealth};
use fleetify_viewmodel::agents::Agent;
use fleetify_viewmodel::settings::providers::{try_standing, KeyHealth, Standing};
use gpui::{
    div, prelude::*, px, App, Context, Div, Entity, EventEmitter, SharedString, Task, Window,
};
use gpui_base::input::InputState;
use tokio::sync::watch;

use super::accounts::{Accounts, AccountsChanged, Login};
use super::checklist::Checklist;
use super::kit::{
    card, change, clear, default_row, disconnect, eye, ghost, pill, primary, redrawn_by, secret,
    title, typed, words, wrong, Boxed, Header, HeaderSwitch,
};
use super::models::KeyChanged;
use crate::assets::mono;
use crate::settings::parts::{code, line};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::mark::loader;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;

/// What is known of the saved key.
enum Preview {
    Unknown,
    Asked,
    Known(Option<SharedString>),
}

pub struct ProviderCard {
    state: Entity<AppState>,
    id: String,
    is_open: bool,
    is_editing: bool,
    key: Entity<InputState>,
    preview: Preview,
    tried: Option<Standing>,
    is_trying: bool,
    is_saving: bool,
    /// Why the key that is typed in couldn't be saved.
    error: Option<SharedString>,
    health: watch::Receiver<Health>,
    checklist: Entity<Checklist>,
    accounts: Option<Entity<Accounts>>,
    _redrawn: Task<()>,
}

impl EventEmitter<KeyChanged> for ProviderCard {}

impl ProviderCard {
    pub fn new(
        state: Entity<AppState>,
        health: &ProviderHealth,
        tile: &Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let key = secret("", window, cx);
        cx.observe(&key, |_, _, cx| cx.notify()).detach();
        let (its, id) = (state.clone(), tile.spec.id.clone());
        let checklist = cx.new(|cx| Checklist::new(its, id, window, cx));
        cx.observe(&checklist, |_, _, cx| cx.notify()).detach();
        let health = health.health();
        Self {
            _redrawn: redrawn_by(health.clone(), cx),
            state,
            id: tile.spec.id.clone(),
            is_open: false,
            is_editing: false,
            key,
            preview: Preview::Unknown,
            tried: None,
            is_trying: false,
            is_saving: false,
            error: None,
            health,
            checklist,
            accounts: None,
        }
    }

    fn turn(&mut self, has_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = !self.is_open;
        cx.notify();
        if !self.is_open {
            self.accounts = None;
            return;
        }
        let (state, id) = (self.state.clone(), self.id.clone());
        let name = SharedString::default();
        let (kind, login) = (AccountKind::Http, Login::default());
        let accounts = cx.new(|cx| Accounts::new(state, id, name, kind, login, window, cx));
        cx.subscribe(&accounts, |_, _, _: &AccountsChanged, cx| {
            cx.emit(KeyChanged)
        })
        .detach();
        self.accounts = Some(accounts);
        if has_key && matches!(self.preview, Preview::Unknown | Preview::Known(None)) {
            self.look_at_key(cx);
        }
    }

    fn look_at_key(&mut self, cx: &mut Context<Self>) {
        self.preview = Preview::Asked;
        let id = self.id.clone();
        let runtime = &self.state.read(cx).runtime;
        let asked = runtime.spawn(providers::get_key_preview(id));
        cx.spawn(async move |this, cx| {
            let answer = asked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                // A key saved meanwhile is another.
                if matches!(this.preview, Preview::Asked) {
                    let preview = answer["preview"].as_str();
                    this.preview = Preview::Known(preview.map(|text| text.to_owned().into()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = typed(&self.key, cx);
        if key.is_empty() || self.is_saving {
            return;
        }
        self.is_saving = true;
        cx.notify();
        let id = self.id.clone();
        let saved = change(&self.state, cx, |host| async move {
            provider_changes::save_key(&*host, id, key).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                match saved {
                    Ok(()) => {
                        this.preview = Preview::Unknown;
                        this.leave(window, cx);
                        cx.emit(KeyChanged);
                    }
                    Err(why) => {
                        // What was typed stays, to try it again.
                        this.error = Some(why.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Goes back to the saved key.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_editing = false;
        self.error = None;
        clear(&self.key, window, cx);
        cx.notify();
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let id = self.id.clone();
        let gone = change(&self.state, cx, |host| async move {
            providers::delete_key(&*host, id).await
        });
        cx.spawn(async move |this, cx| {
            let _ = gone.await;
            let _ = this.update(cx, |this, cx| {
                this.preview = Preview::Unknown;
                this.tried = None;
                cx.emit(KeyChanged);
                cx.notify();
            });
        })
        .detach();
    }

    /// Tries the key that is typed in.
    fn try_key(&mut self, cx: &mut Context<Self>) {
        let key = typed(&self.key, cx);
        if key.is_empty() || self.is_trying {
            return;
        }
        self.is_trying = true;
        self.tried = None;
        cx.notify();
        let state = self.state.read(cx);
        let (services, id) = (state.services.clone(), self.id.clone());
        let tried = state
            .runtime
            .spawn(async move { providers::test_connection(&*services, id, key).await });
        cx.spawn(async move |this, cx| {
            let answer = tried.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.is_trying = false;
                this.tried = Some(try_standing(&answer));
                cx.notify();
            });
        })
        .detach();
    }

    fn saved_key(
        &self,
        tile: &Agent,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = match &self.preview {
            Preview::Asked => "loading…".into(),
            Preview::Known(Some(preview)) => preview.clone(),
            _ => "saved".into(),
        };
        let shown = div()
            .flex()
            .min_w_0()
            .font_family(mono(cx))
            .text_size(px(12.5))
            .text_color(palette.high())
            .child(label(shown).cut());
        let edit = ghost("Edit", palette, true, window, cx)
            .child(label("Edit"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_editing = true;
                cx.notify();
            }));
        let gone = tile.connected.then(|| {
            disconnect(window, cx).on_click(cx.listener(|this, _, _, cx| this.disconnect(cx)))
        });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(shown)
                    .child(words("✓ Saved", 11.0, palette.dim()).flex_none()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(6.0))
                    .child(edit)
                    .children(gone),
            )
    }

    fn new_key(
        &self,
        tile: &Agent,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = &tile.spec.display_name;
        let (says, hint) = if self.is_editing {
            let key = match &self.preview {
                Preview::Known(Some(preview)) => preview.as_ref(),
                _ => "key",
            };
            (
                format!("Replacing {key}"),
                format!("Replace key for {name}…"),
            )
        } else {
            ("API Key".to_owned(), format!("Paste your {name} key"))
        };
        self.key
            .update(cx, |key, cx| key.set_placeholder(hint, window, cx));
        let has_key = !typed(&self.key, cx).is_empty();
        let look = Boxed {
            radius: 8.0,
            x: 11.0,
            is_mono: false,
            is_flat: true,
            ..Boxed::FIELD
        };
        let field = look.show(&self.key, palette, window, cx).pr(px(32.0));
        let field = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(field)
            .child(eye(&self.key, palette, window, cx));
        let can_try = has_key && !self.is_trying;
        let test = ghost("Test", palette, can_try, window, cx)
            .when(!can_try, |button| button.opacity(0.5))
            .map(|button| {
                if self.is_trying {
                    button.child(loader(12.0, palette.med()))
                } else {
                    button.child(label("Test"))
                }
            })
            .when(can_try, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.try_key(cx)))
            });
        let can_save = has_key && !self.is_saving;
        let save = primary(
            "Save",
            [6.0, 14.0, 8.0],
            palette,
            if can_save { 1.0 } else { 0.5 },
            window,
            cx,
        )
        .map(|button| {
            if self.is_saving {
                button.child(loader(12.0, hsla(palette.theme.color.surface.card)))
            } else {
                button.child(label("Save"))
            }
        })
        .when(can_save, |button| {
            button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
        });
        let can_leave = self.is_editing || (tile.has_key && self.error.is_some());
        let cancel = can_leave.then(|| {
            ghost("Cancel", palette, true, window, cx)
                .child(label("Cancel"))
                .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx)))
        });
        let gone = (tile.connected && !self.is_editing).then(|| {
            let gone = disconnect(window, cx);
            let gone = gone.on_click(cx.listener(|this, _, _, cx| this.disconnect(cx)));
            div().flex().mt(px(10.0)).child(gone)
        });
        let tried = self.tried.as_ref();
        let tried = tried.map(|tried| div().flex().mt(px(8.0)).child(pill(tried, palette)));
        div()
            .child(title(says, palette).mb(px(8.0)))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(field)
                    .child(test)
                    .child(save)
                    .children(cancel),
            )
            .children(tried)
            .children(
                self.error
                    .clone()
                    .map(|error| wrong(error, 11.5).mt(px(8.0))),
            )
            .children(gone)
    }

    fn body(
        &self,
        tile: &Agent,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // The key can be there though saving it failed later on.
        let key = if tile.has_key && !self.is_editing && self.error.is_none() {
            self.saved_key(tile, palette, window, cx)
        } else {
            self.new_key(tile, palette, window, cx)
        };
        let default = tile.connected.then(|| {
            let this = cx.weak_entity();
            let make = move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let id = this.id.clone();
                    change(&this.state, cx, |host| async move {
                        providers::set_default(&*host, id, None).await
                    });
                });
            };
            default_row(tile.is_default, false, palette, window, cx, make)
                .pt(px(10.0))
                .pb(px(2.0))
                .border_t_1()
                .border_color(line(palette))
        });
        let auth = &tile.spec.auth;
        let env = auth.env_hint.clone().filter(|name| !name.is_empty());
        let env = env.filter(|_| auth.kind == "bearer").map(|name| {
            div()
                .mt(px(10.0))
                .text_size(px(11.0))
                .text_color(palette.dim())
                .child(rich(vec![
                    ("Falls back to ".into(), Look::default()),
                    (name.into(), code(cx)),
                    (" env var when no key is saved.".into(), Look::default()),
                ]))
        });
        div()
            .px(px(14.0))
            .pb(px(14.0))
            .border_t_1()
            .border_color(line(palette))
            .child(key.pt(px(14.0)).pb(px(12.0)))
            .children(default)
            .child(self.checklist.clone())
            .children(env)
            .children(self.accounts.clone())
    }
}

impl Render for ProviderCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = &self.state.read(cx).lineup().agents;
        let Some(tile) = agents.iter().find(|tile| tile.spec.id == self.id).cloned() else {
            return div();
        };
        let health = self.health.borrow().keys.get(&self.id).cloned();
        let health = health.unwrap_or_default();
        let answers = matches!(health, KeyHealth::Ok { .. });
        self.checklist
            .update(cx, |list, cx| list.set_connected(answers, cx));
        let count = self.checklist.read(cx).models(&tile).len();
        let url = tile.spec.default_base_url.as_deref().unwrap_or_default();
        let (this, has_key, is_on) = (cx.weak_entity(), tile.has_key, tile.connected);
        let turned = this.clone();
        let header = Header {
            tool: self.id.clone().into(),
            name: tile.spec.display_name.clone().into(),
            about: format!("{count} models · {url}").into(),
            is_default: tile.is_default,
            standing: health.standing(),
            is_open: self.is_open,
            before_arrow: 6.0,
            action: None,
            turn: Rc::new(move |window, cx| {
                let _ = turned.update(cx, |this, cx| this.turn(has_key, window, cx));
            }),
            switch: Some(HeaderSwitch {
                is_on,
                dims: true,
                titles: (
                    "Enabled — uncheck to hide from picker",
                    "Disabled — toggle on to enable in Fleet",
                ),
                turn: Rc::new(move |_, cx| {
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
        let is_open = self.is_open;
        let body = is_open.then(|| self.body(&tile, palette, window, cx));
        card(palette).child(header).children(body)
    }
}
