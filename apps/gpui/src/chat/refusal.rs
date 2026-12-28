//! A turn on a server that didn't start, and how to fix why
//! (`remote/remote-refusal-card.tsx`).

use fleetify_host::terminal::{Agent, Job};
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::RefusalCard;
use fleetify_viewmodel::remote::session::{agent_of, fixes, ready, Fix};
use gpui::{
    div, prelude::*, px, relative, Context, Entity, FontWeight, SharedString, Stateful, Window,
};

use crate::assets::Icon;
use crate::settings::Tab;
use crate::state::AppState;
use crate::terminal::{self, Ended};
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph};

pub struct Refusal {
    state: Entity<AppState>,
    card: RefusalCard,
    /// The message that it is in.
    message: String,
    is_checking: bool,
    /// Why it couldn't be found out whether it is fixed.
    error: Option<SharedString>,
}

impl Refusal {
    pub fn new(state: Entity<AppState>, card: RefusalCard, message: String) -> Self {
        Self {
            state,
            card,
            message,
            is_checking: false,
            error: None,
        }
    }

    pub fn show(&mut self, card: &RefusalCard) {
        if self.card != *card {
            self.card.clone_from(card);
        }
    }

    fn agent(&self, cx: &Context<Self>) -> String {
        let state = self.state.read(cx);
        let session = state.session(&self.card.session_id);
        let tool = session.map_or("", |session| &*session.tool);
        agent_of(&self.card, tool, state.lineup())
    }

    /// Looks whether it is fixed.
    fn check(&mut self, cx: &mut Context<Self>) {
        // A press, or a terminal that ended, doesn't start another.
        if self.is_checking {
            return;
        }
        self.is_checking = true;
        self.error = None;
        cx.notify();
        let state = self.state.read(cx);
        let session = state.session(&self.card.session_id);
        let folder = session.and_then(|session| session.remote_workdir.clone());
        let fixed = state.remote.read(cx).is_fixed(&self.card, folder);
        let chats = state.chats().clone();
        let (session, message) = (self.card.session_id.clone(), self.message.clone());
        cx.spawn(async move |this, cx| {
            let fixed = fixed.await;
            // Also once the card is scrolled out of sight.
            if fixed == Ok(true) {
                chats.refusal_fixed(&session, &message);
            }
            let _ = this.update(cx, |this, cx| {
                this.is_checking = false;
                this.error = fixed.err().map(Into::into);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_terminal(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        let is_shell = job == Job::Shell;
        let server = (self.card.connection_id.clone(), self.card.server.clone());
        let opened = terminal::open(&self.state, server, job, window, cx);
        if !is_shell {
            cx.subscribe(&opened, |this, _, Ended(code), cx| {
                if *code == Some(0) {
                    this.check(cx);
                }
            })
            .detach();
        }
    }

    fn run(&mut self, fix: Fix, window: &mut Window, cx: &mut Context<Self>) {
        let agent = || Agent {
            id: self.card.provider_id.clone().unwrap_or_default(),
            name: self.agent(cx),
        };
        match fix {
            Fix::SignIn => self.open_terminal(Job::SignIn(agent()), window, cx),
            Fix::Install => self.open_terminal(Job::Install(agent()), window, cx),
            Fix::Terminal => self.open_terminal(Job::Shell, window, cx),
            Fix::Settings => self
                .state
                .update(cx, |state, cx| state.open_settings(Tab::Remote, cx)),
            Fix::PickFolder => {
                let session = self.card.session_id.clone();
                self.state.update(cx, |state, cx| {
                    state.to_move = Some(session);
                    cx.notify();
                });
            }
            Fix::ServerSignIn => {
                let remote = self.state.read(cx).remote.clone();
                remote.update(cx, |remote, cx| {
                    remote.sign_in(&self.card.connection_id, cx)
                });
            }
            Fix::CheckAgain => self.check(cx),
        }
    }
}

impl Render for Refusal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let agent = self.agent(cx);
        if self.card.ready {
            return div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .text_size(px(sizes::S13))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.low())
                .child(icon(Icon::Check, 13.0))
                .child(div().min_w_0().child(paragraph(ready(&self.card, &agent))))
                .into_any_element();
        }
        let is_checking = self.is_checking;
        let mut buttons = Vec::new();
        for (nth, (name, fix)) in fixes(&self.card, &agent).into_iter().enumerate() {
            let is_busy = is_checking && fix == Fix::CheckAgain;
            buttons.push(
                button(name, nth == 0, is_busy, palette).when(!is_busy, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.run(fix, window, cx);
                    }))
                }),
            );
        }
        let head = div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .mt(px(2.0))
                    .text_color(palette.dim())
                    .child(icon(Icon::Server, 14.0)),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(px(sizes::S13))
                    .line_height(relative(1.45))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(paragraph(self.card.message.clone())),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(9.0))
            .max_w(px(520.0))
            .px(px(13.0))
            .py(px(11.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .bg(palette.srf())
            .child(head)
            .children(self.error.clone().map(|why| {
                div()
                    .text_size(px(sizes::S11_5))
                    .line_height(relative(1.5))
                    .text_color(palette.dim())
                    .child(paragraph(why))
            }))
            .when(!buttons.is_empty(), |card| {
                card.child(div().flex().flex_wrap().gap(px(6.0)).children(buttons))
            })
            .into_any_element()
    }
}

/// A button of the card. The first is the one that helps most.
fn button(name: String, is_first: bool, is_busy: bool, palette: Palette) -> Stateful<gpui::Div> {
    let name = SharedString::from(name);
    let color = if is_first {
        hsla(palette.theme.color.surface.card)
    } else {
        palette.med()
    };
    pressable(name.clone(), name.clone())
        .gap(px(6.0))
        .py(px(5.0))
        .px(px(11.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .text_color(color)
        .map(|button| {
            if is_first {
                button.bg(palette.high()).font_weight(FontWeight::SEMIBOLD)
            } else {
                button
                    .border_1()
                    .border_color(hsla(palette.theme.color.border.strong))
                    .font_weight(FontWeight::MEDIUM)
            }
        })
        .when(is_busy, |button| {
            button.opacity(0.6).child(loader(11.0, color))
        })
        .child(label(name))
}
