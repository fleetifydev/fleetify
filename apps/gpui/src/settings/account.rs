//! Settings → Account: who is signed in, and where.

use std::time::Duration;

use chrono::{Local, TimeZone as _};
use fleetify_viewmodel::account::Account;
use gpui::{
    div, prelude::*, px, relative, ClipboardItem, Context, Div, Entity, FontWeight, SharedString,
    Task, Window,
};

use super::devices::Devices;
use super::parts::{button, card, filled, heading, line, medium, row, strong_line, value};
use super::parts::{Tone, Tones, GREEN};
use crate::assets::{mono, Icon};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const DASHBOARD: &str = "https://app.fleetify.dev/dashboard/settings";
/// How long a copy is confirmed.
const SAID: Duration = Duration::from_millis(1400);

pub struct AccountPage {
    state: Entity<AppState>,
    devices: Entity<Devices>,
    /// "December 2026"
    member_since: SharedString,
    /// The ID was just copied.
    is_copied: bool,
    uncopied: Task<()>,
}

impl AccountPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let remembered = &state.read(cx).remembered;
        let since = remembered.get().member_since.unwrap_or_else(|| {
            let now = Local::now().timestamp_millis();
            remembered.update(|state| state.member_since = Some(now));
            now
        });
        let since = Local.timestamp_millis_opt(since).single();
        Self {
            devices: cx.new(|cx| Devices::new(state.clone(), window, cx)),
            member_since: since
                .map_or_else(|| "—".to_owned(), |since| since.format("%B %Y").to_string())
                .into(),
            state,
            is_copied: false,
            uncopied: Task::ready(()),
        }
    }

    fn copy(&mut self, id: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(id));
        self.is_copied = true;
        self.uncopied = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID).await;
            let _ = this.update(cx, |this, cx| {
                this.is_copied = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    fn details(
        &self,
        account: &Account,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const NONE: &str = "—";
        let name = account.own_name.clone();
        let name = name.unwrap_or_else(|| NONE.to_owned());
        let id = account.id.clone().filter(|id| !id.is_empty());
        let shown = id.as_deref().map_or_else(|| NONE.to_owned(), shortened);
        let tones = Tones {
            rest: Tone {
                text: palette.low(),
                fill: palette.srf(),
                edge: line(palette),
            },
            hovered: Tone {
                text: palette.high(),
                fill: palette.srf(),
                edge: strong_line(palette),
            },
        };
        let mark = if self.is_copied {
            div()
                .text_color(gpui::rgb(GREEN))
                .child(icon(Icon::Check, 11.0))
        } else {
            div().child(icon(Icon::Copy, 11.0))
        };
        let copy = button("Copy ID", tones, 6.0, true, window, cx)
            .gap(px(6.0))
            .py(px(5.0))
            .px(px(9.0))
            .font_family(mono(cx))
            .text_size(px(11.5))
            .child(label(shown))
            .child(mark)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(id) = id.clone() {
                    this.copy(id, cx);
                }
            }));
        card(palette)
            .child(
                row("Display name")
                    .about("Shown in chat exports and the sidebar.")
                    .control(value(name, palette)),
            )
            .child(
                row("Email")
                    .about("Managed by your Fleetify identity.")
                    .control(value(account.email.clone().unwrap_or_default(), palette)),
            )
            .child(
                row("Account ID")
                    .about("Reference this when contacting support.")
                    .control(titled(copy, "Copy ID")),
            )
            .child(
                row("Member since")
                    .about("When you first joined Fleetify on this device.")
                    .last()
                    .control(value(self.member_since.clone(), palette)),
            )
    }
}

/// The start and the end of an ID.
fn shortened(id: &str) -> String {
    let letters: Vec<char> = id.chars().collect();
    let start: String = letters.iter().take(8).collect();
    let end: String = letters
        .iter()
        .skip(letters.len().saturating_sub(4))
        .collect();
    format!("{start}…{end}")
}

/// The first letters of the name, or of what else there is.
fn initials(account: &Account) -> String {
    let words = account.own_name.as_deref().unwrap_or_default();
    let letters: String = words
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect();
    let email = account.email.as_deref().unwrap_or_default();
    let letter = || email.chars().next().unwrap_or('?').to_string();
    let letters = if letters.is_empty() {
        letter()
    } else {
        letters
    };
    letters.to_uppercase()
}

fn head(account: &Account, palette: Palette) -> Div {
    let email = account.email.clone().unwrap_or_default();
    let name = account
        .own_name
        .clone()
        .or_else(|| account.email.clone())
        .unwrap_or_else(|| "Anonymous".to_owned());
    let picture = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(56.0))
        .rounded(px(14.0))
        .border_1()
        .border_color(line(palette))
        .bg(filled(palette))
        .text_size(px(19.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(initials(account)).spacing(0.02));
    let named = div()
        .flex()
        .text_size(px(17.0))
        .line_height(relative(1.25))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(name).spacing(-0.012).cut());
    let reached = div()
        .flex()
        .mt(px(4.0))
        .text_size(px(12.5))
        .line_height(relative(1.4))
        .text_color(palette.low())
        .child(label(email).cut());
    div()
        .flex()
        .items_center()
        .gap(px(16.0))
        .pt(px(4.0))
        .pb(px(22.0))
        .mb(px(6.0))
        .child(picture)
        .child(div().flex_1().min_w_0().child(named).child(reached))
}

impl Render for AccountPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let account = self.state.read(cx).account.clone();
        const CHANGE: &str = "Change settings";
        let change = button(CHANGE, Tones::ghost(palette), 7.0, true, window, cx);
        let change = medium(change)
            .child(label(CHANGE))
            .child(icon(Icon::ExternalLink, 12.0))
            .on_click(|_, _, cx| cx.open_url(DASHBOARD));
        const LEAVE: &str = "Sign out";
        let state = self.state.clone();
        let leave = medium(button(LEAVE, Tones::danger(), 7.0, true, window, cx))
            .child(label(LEAVE))
            .on_click(move |_, _, cx| state.read(cx).sign_out(cx));
        div()
            .child(head(&account, palette))
            .child(heading("Account details", palette))
            .child(self.details(&account, palette, window, cx))
            .child(div().flex().mb(px(22.0)).child(change))
            .child(heading("Devices and sign-ins", palette))
            .child(self.devices.clone())
            .child(heading("Sign out", palette))
            .child(
                card(palette).child(
                    row("Sign out of Fleetify")
                        .about("You'll need to sign in again to use Fleet.")
                        .last()
                        .control(leave),
                ),
            )
    }
}
