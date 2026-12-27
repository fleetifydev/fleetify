//! A saved server (`settings/remote/connection-card.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use fleetify_client::protocol::{Probe, Server, ServerRemoved, ServerState};
use fleetify_viewmodel::remote::{
    destination, found, in_use, mode_name, policy_name, retry_note, standing, system,
};
use fleetify_viewmodel::settings::providers::{Standing, Tone};
use gpui::{
    canvas, div, prelude::*, px, AnyElement, Bounds, Context, DismissEvent, Div, Entity,
    FontWeight, Hsla, Pixels, SharedString, Window,
};

use super::details::details;
use super::kit::{error_color, pressed_by, Kind};
use super::menu::{Pick, ServerMenu};
use super::Remote;
use crate::assets::Icon;
use crate::remote::Deed;
use crate::settings::parts::{line, small_text, RED};
use crate::settings::providers::kit::{dot_drawing, pill};
use crate::state::not_here_yet;
use crate::theme::{palette, Palette};
use crate::ui::dialog::Question;
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// What a server's card knows besides the server.
#[derive(Default)]
pub struct Card {
    /// What was asked for and isn't answered yet.
    asked: Vec<Deed>,
    /// Why something was refused.
    notice: Option<SharedString>,
    shows_details: bool,
    menu_at: Rc<Cell<Bounds<Pixels>>>,
    menu: Option<Entity<ServerMenu>>,
}

impl Remote {
    fn of(&mut self, id: &str) -> &mut Card {
        self.cards.entry(id.to_owned()).or_default()
    }

    fn run(&mut self, deed: Deed, id: &str, cx: &mut Context<Self>) {
        let answer = self.servers.read(cx).run(deed, id);
        let card = self.of(id);
        card.notice = None;
        card.asked.push(deed);
        cx.notify();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                // It may have been removed meanwhile.
                let Some(card) = this.cards.get_mut(&id) else {
                    return;
                };
                if let Some(nth) = card.asked.iter().position(|asked| *asked == deed) {
                    card.asked.remove(nth);
                }
                if let Err(why) = answer {
                    card.notice = Some(why.into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_to_remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = self.servers.read(cx).known().get(id) else {
            return;
        };
        let question = Question {
            title: format!("Remove {}?", server.setup.name).into(),
            message: Some(
                "Fleetify forgets this server. Nothing changes on the server itself.".into(),
            ),
            agree: "Remove".into(),
            is_destructive: true,
            ..Question::default()
        };
        let (this, id) = (cx.weak_entity(), id.to_owned());
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| {
            let remove = move |_, _: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |this, cx| this.remove(&id, cx));
            };
            overlays.ask(question, remove, window, cx);
        });
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let removed = self
            .servers
            .update(cx, |servers, cx| servers.remove(id, cx));
        self.of(id).notice = None;
        cx.notify();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = removed.await;
            let _ = this.update(cx, |this, cx| {
                let Some(server) = this.servers.read(cx).known().get(&id) else {
                    return;
                };
                let notice = match answer {
                    Ok(ServerRemoved::Gone) => return,
                    Ok(ServerRemoved::InUse(sessions)) => in_use(&server.setup.name, &sessions),
                    Err(why) => why,
                };
                this.of(&id).notice = Some(notice.into());
                cx.notify();
            });
        })
        .detach();
    }

    fn turn_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let card = self.of(id);
        if let Some(menu) = card.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let at = card.menu_at.clone();
        let this = cx.weak_entity();
        let of = id.to_owned();
        let run = move |pick, window: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| match pick {
                Pick::Edit => this.edit(&of, window, cx),
                Pick::Probe => this.run(Deed::Probe, &of, cx),
                Pick::Terminal => {
                    not_here_yet(&this.state, "The terminal on a server", window, cx);
                }
                Pick::Remove => this.ask_to_remove(&of, window, cx),
            });
        };
        let menu = cx.new(|cx| ServerMenu::new(at, run, cx));
        let of = id.to_owned();
        cx.subscribe(&menu, move |this, closed, _: &DismissEvent, _| {
            if let Some(card) = this.cards.get_mut(&of) {
                card.menu.take_if(|menu| *menu == closed);
            }
        })
        .detach();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.of(id).menu = Some(menu);
        cx.notify();
    }

    /// The one thing to do about the connection as it stands.
    fn action(&mut self, server: &Server, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (name, deed) = match &server.state {
            ServerState::Disconnected => ("Connect", Some(Deed::Connect)),
            ServerState::Error { .. } => ("Retry", Some(Deed::Connect)),
            ServerState::Connected { .. } => ("Disconnect", Some(Deed::Disconnect)),
            // Disconnecting stops the attempt.
            ServerState::Connecting => ("Cancel", Some(Deed::Disconnect)),
            ServerState::NeedsYou { .. } => ("Open", None),
        };
        let asked = &self.of(&server.id).asked;
        let is_enabled = deed.is_none_or(|deed| !asked.contains(&deed));
        let id = server.id.clone();
        let prompt = match &server.state {
            ServerState::NeedsYou { prompt_id } => Some(prompt_id.clone()),
            _ => None,
        };
        // One button whatever it says, so that it keeps the keyboard.
        let button = pressed_by("connection", Kind::Outline, is_enabled, window, cx)
            .aria_label(name)
            .py(px(5.0))
            .px(px(11.0))
            .child(label(name))
            .when(is_enabled, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(deed) = deed {
                        this.run(deed, &id, cx);
                    } else if let Some(prompt) = &prompt {
                        this.servers
                            .update(cx, |servers, cx| servers.open_prompt(prompt, cx));
                    }
                }))
            });
        div().flex().child(button)
    }

    fn menu_button(
        &mut self,
        server: &Server,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let at = self.of(&server.id).menu_at.clone();
        let id = server.id.clone();
        let name = format!("Actions for {}", server.setup.name);
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ());
        pressed_by(name, Kind::Plain, true, window, cx)
            .p(px(6.0))
            .child(icon(Icon::Ellipsis, 15.0))
            .child(places.absolute().inset(px(-1.0)))
            .on_click(cx.listener(move |this, _, window, cx| this.turn_menu(&id, window, cx)))
    }

    /// How the connection stands, with what to do about it.
    fn status(
        &mut self,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let standing = standing(&server.state);
        let note =
            retry_note(&server.state).map(|note| small_text(note, palette.dim()).mt(px(4.0)));
        let details = match &server.state {
            ServerState::Error { why, .. } => {
                let (this, id) = (cx.weak_entity(), server.id.clone());
                let is_open = self.of(&id).shows_details;
                details(&why.detail, is_open, window, cx, move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.of(&id).shows_details = !is_open;
                        cx.notify();
                    });
                })
            }
            _ => None,
        };
        let shown = if standing.tone == Tone::Bad {
            wrapping_pill(&standing, palette)
        } else {
            div().flex().child(pill(&standing, palette))
        };
        let buttons = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .child(self.action(server, window, cx))
            .child(self.menu_button(server, window, cx));
        div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // The pill stands on a line of text.
                    .pt(px(4.0 + 2.0))
                    .child(shown)
                    .children(note)
                    .children(details),
            )
            .child(buttons)
    }

    pub(super) fn card(
        &mut self,
        server: &Server,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = palette(window, cx);
        let setup = &server.setup;
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(30.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_color(palette.dim())
            .child(icon(Icon::Server, 15.0));
        let system = server.probe.as_ref().map(system).unwrap_or_default();
        let mut place = destination(setup);
        if !system.is_empty() {
            place = format!("{place} · {system}");
        }
        let place = titled(div().id("place"), place.clone())
            .flex()
            .min_w_0()
            // On the baseline of the name.
            .mt(px(2.0))
            .text_size(px(12.0))
            .text_color(palette.dim())
            .child(label(place).cut());
        let title = div()
            .flex()
            .items_start()
            .gap(px(10.0))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label(setup.name.clone())),
            )
            .child(place);
        let status = self.status(server, palette, window, cx);
        let defaults = format!(
            "New sessions: {} · Commands: {}",
            mode_name(setup.default_mode),
            policy_name(setup.policy),
        );
        let card = self.of(&server.id);
        let is_probing = card.asked.contains(&Deed::Probe);
        let notice = card.notice.clone();
        div()
            .flex()
            .gap(px(12.0))
            .py(px(14.0))
            .px(px(16.0))
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(title)
                    .child(status)
                    .children(probe_lines(server.probe.as_ref(), is_probing, palette))
                    .child(small_text(defaults, palette.dim()))
                    .children(notice.map(|why| small_text(why, error_color(palette)))),
            )
    }
}

/// The pill of an error, which takes the lines it needs.
fn wrapping_pill(standing: &Standing, palette: Palette) -> Div {
    let red: Hsla = gpui::rgb(RED).into();
    div()
        .flex()
        .items_start()
        .gap(px(7.0))
        .child(
            div()
                .flex_none()
                .mt(px(5.0))
                .child(dot_drawing().text_color(red)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .line_height(px(17.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.med())
                .child(paragraph(standing.text.clone())),
        )
}

/// What was found on a server (`settings/remote/probe-line.tsx`).
fn probe_lines(probe: Option<&Probe>, is_probing: bool, palette: Palette) -> Vec<AnyElement> {
    const SIGN_IN: u32 = 0xca_8a_04;
    let said = |text: &'static str| small_text(text, palette.low()).into_any_element();
    if is_probing {
        return vec![said("Checking what's on this server…")];
    }
    let Some(found) = probe.map(found) else {
        return Vec::new();
    };
    let agents = if found.agents.is_empty() {
        said("No agents found on this server.")
    } else {
        let mut parts = vec![("On this server:".to_owned(), palette.low())];
        for (nth, (text, signs_in)) in found.agents.into_iter().enumerate() {
            if nth > 0 {
                parts.push(("·".to_owned(), palette.dim()));
            }
            let color = if signs_in {
                gpui::rgb(SIGN_IN).into()
            } else {
                palette.med()
            };
            parts.push((text, color));
        }
        let parts = parts.into_iter().map(|(text, color)| {
            div()
                .flex()
                .h(px(18.0))
                .items_center()
                .text_color(color)
                .child(label(text))
        });
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(6.0))
            .text_size(px(12.0))
            .children(parts)
            .into_any_element()
    };
    let blocker = found.blocker.map(said);
    [agents].into_iter().chain(blocker).collect()
}
