//! Cloudflare's models, which run on the user's own account
//! (`models/cloudflare-config-card.tsx`).

use std::rc::Rc;

use fleetify_desktop::providers;
use fleetify_viewmodel::agents::Agent;
use fleetify_viewmodel::settings::providers::cloudflare_standing;
use gpui::{
    div, prelude::*, px, relative, Context, Div, Entity, EventEmitter, FontWeight, SharedString,
    Window,
};
use gpui_base::input::InputState;

use super::checklist::Checklist;
use super::kit::{
    card, change, clear, disconnect, eye, outlined, primary, prose, secret, typed, words, wrong,
    Boxed, Header, HeaderSwitch, GREEN,
};
use super::models::{KeyChanged, CLOUDFLARE};
use crate::assets::Icon;
use crate::settings::parts::{line, RED};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;

const TOKEN_PAGE: &str = "https://dash.cloudflare.com/?to=/:account/ai/workers-ai";

pub struct CloudflareCard {
    state: Entity<AppState>,
    is_open: bool,
    is_editing: bool,
    token: Entity<InputState>,
    account: Entity<InputState>,
    is_busy: bool,
    error: Option<SharedString>,
    checklist: Entity<Checklist>,
}

impl EventEmitter<KeyChanged> for CloudflareCard {}

impl CloudflareCard {
    pub fn new(
        state: Entity<AppState>,
        tile: &Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let token = secret("Paste your Cloudflare API token", window, cx);
        let account = field::field("Account ID (32-char hex, from the same page)", window, cx);
        for field in [&token, &account] {
            cx.observe(field, |_, _, cx| cx.notify()).detach();
        }
        let its = state.clone();
        let checklist = cx.new(|cx| Checklist::new(its, CLOUDFLARE.to_owned(), window, cx));
        cx.observe(&checklist, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            is_open: !tile.has_key,
            is_editing: false,
            token,
            account,
            is_busy: false,
            error: None,
            checklist,
        }
    }

    /// Starts over with empty fields.
    fn edit(&mut self, is_editing: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_editing = is_editing;
        self.error = None;
        clear(&self.token, window, cx);
        clear(&self.account, window, cx);
        cx.notify();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (token, account) = (typed(&self.token, cx), typed(&self.account, cx));
        if token.is_empty() || account.is_empty() || self.is_busy {
            return;
        }
        self.is_busy = true;
        self.error = None;
        cx.notify();
        let client = self.state.read(cx).client.clone();
        let done = change(&self.state, cx, |host| async move {
            let refusal = match client.check_cloudflare(&token, &account).await {
                Ok(check) if check.valid => None,
                Ok(check) => Some(check.error),
                Err(error) => {
                    tracing::warn!(%error, "the token couldn't be checked");
                    Some(None)
                }
            };
            if let Some(error) = refusal {
                return serde_json::json!({ "ok": false, "error": error });
            }
            let saved = providers::set_key(&*host, CLOUDFLARE.to_owned(), token).await;
            if saved["ok"] != true {
                return saved;
            }
            providers::set_cloudflare_account_id(&*host, account).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = done.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                if answer["ok"] == true {
                    this.edit(false, window, cx);
                    cx.emit(KeyChanged);
                } else {
                    let otherwise = "Couldn't verify the token for this account.";
                    this.error = Some(super::kit::why(&answer, otherwise));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn disconnect(&self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = change(&self.state, cx, |host| async move {
            providers::delete_key(&*host, CLOUDFLARE.to_owned()).await;
            providers::set_cloudflare_account_id(&*host, String::new()).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let _ = gone.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.edit(false, window, cx);
                cx.emit(KeyChanged);
            });
        })
        .detach();
    }

    fn saved(
        &self,
        count: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let replace = outlined("Replace token", palette, true, window, cx)
            .child(label("Replace token"))
            .on_click(cx.listener(|this, _, window, cx| this.edit(true, window, cx)));
        let gone = disconnect(window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx)));
        let says = format!(
            "{count} models available in the composer picker. Selecting one runs inference \
             straight on your Cloudflare account — no Worker is deployed."
        );
        let is_saved = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(8.0))
            .child(words("✓", 12.5, gpui::rgb(GREEN).into()))
            .child(prose(
                "API token saved in your OS keychain.",
                12.5,
                palette.high(),
            ));
        div()
            .pt(px(14.0))
            .pb(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(is_saved)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(6.0))
                            .child(replace)
                            .child(gone),
                    ),
            )
            .child(prose(says, 11.0, palette.dim()).mt(px(8.0)))
            .child(self.checklist.clone())
    }

    fn connecting(
        &self,
        tile: &Agent,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let strong = Look {
            weight: Some(FontWeight::BOLD),
            ..Look::default()
        };
        let plain = Look::default;
        let says = rich(vec![
            ("1. Open Workers AI, then ".into(), plain()),
            (
                "Use REST API → Create a Workers AI API Token".into(),
                strong.clone(),
            ),
            (
                " → Create → Copy. 2. On the same page, copy your ".into(),
                plain(),
            ),
            ("Account ID".into(), strong),
            (". 3. Paste both below.".into(), plain()),
        ]);
        let page = "Open Cloudflare Workers AI";
        let page = outlined(page, palette, true, window, cx)
            .child(icon(Icon::ExternalLink, 12.0))
            .child(label(page))
            .on_click(|_, _, cx| cx.open_url(TOKEN_PAGE));
        let token = Boxed::FIELD
            .show(&self.token, palette, window, cx)
            .pr(px(32.0));
        let token = div()
            .relative()
            .child(token)
            .child(eye(&self.token, palette, window, cx));
        let account = Boxed::FIELD.show(&self.account, palette, window, cx);
        let is_filled = [&self.token, &self.account]
            .iter()
            .all(|field| !typed(field, cx).is_empty());
        let can_connect = is_filled && !self.is_busy;
        let connect = "Verify & Connect";
        let connect = primary(
            connect,
            [6.0, 14.0, 7.0],
            palette,
            if can_connect { 1.0 } else { 0.5 },
            window,
            cx,
        )
        .children(
            self.is_busy
                .then(|| loader(12.0, hsla(palette.theme.color.surface.card))),
        )
        .child(label(connect))
        .when(can_connect, |button| {
            button.on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)))
        });
        let has_saved = tile.has_key && self.error.is_some();
        let cancel = ((tile.connected && self.is_editing) || has_saved).then(|| {
            outlined("Cancel", palette, true, window, cx)
                .child(label("Cancel"))
                .on_click(cx.listener(|this, _, window, cx| this.edit(false, window, cx)))
        });
        let error = self.error.clone().map(|error| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .mt(px(8.0))
                .text_color(gpui::rgb(RED))
                .child(icon(Icon::X, 12.0))
                .child(wrong(error, 11.5).min_w_0())
        });
        div()
            .child(
                div()
                    .pt(px(14.0))
                    .pb(px(8.0))
                    .text_size(px(12.0))
                    .line_height(relative(1.55))
                    .text_color(palette.low())
                    .child(says),
            )
            .child(div().flex().mb(px(12.0)).child(page))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(token)
                    .child(account)
                    .child(div().flex().gap(px(6.0)).child(connect).children(cancel)),
            )
            .children(error)
    }
}

impl Render for CloudflareCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agents = &self.state.read(cx).lineup().agents;
        let Some(tile) = agents
            .iter()
            .find(|tile| tile.spec.id == CLOUDFLARE)
            .cloned()
        else {
            return div();
        };
        self.checklist
            .update(cx, |list, cx| list.set_connected(tile.connected, cx));
        let count = self.checklist.read(cx).models(&tile).len();
        let (this, is_on) = (cx.weak_entity(), tile.connected);
        let turned = this.clone();
        let header = Header {
            tool: CLOUDFLARE.into(),
            name: tile.spec.display_name.clone().into(),
            about: format!("{count} models · serverless GPU inference").into(),
            is_default: false,
            standing: cloudflare_standing(&tile),
            is_open: self.is_open,
            before_arrow: 4.0,
            action: None,
            turn: Rc::new(move |_, cx| {
                let _ = turned.update(cx, |this, cx| {
                    this.is_open = !this.is_open;
                    cx.notify();
                });
            }),
            switch: Some(HeaderSwitch {
                is_on,
                dims: false,
                titles: (
                    "Enabled — toggle off to hide from the picker",
                    "Disabled — toggle on to use in Fleet",
                ),
                turn: Rc::new(move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        change(&this.state, cx, |host| async move {
                            providers::set_enabled(&*host, CLOUDFLARE.to_owned(), !is_on).await
                        });
                    });
                }),
            }),
        };
        let header = header.show(palette, window, cx);
        let body = self.is_open.then(|| {
            // A token that was saved without its account is no connection.
            let is_done = !self.is_editing && !self.is_busy && self.error.is_none();
            let shown = if tile.has_key && is_done {
                self.saved(count, palette, window, cx)
            } else {
                self.connecting(&tile, palette, window, cx)
            };
            div()
                .px(px(14.0))
                .pb(px(14.0))
                .border_t_1()
                .border_color(line(palette))
                .child(shown)
        });
        card(palette).child(header).children(body)
    }
}
