//! The line over a chat: the session's title, to rename in place, and its
//! menu (`SessionBreadcrumb`, `HeaderSessionTitle`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::{Session, SessionChange};
use fleetify_viewmodel::draft;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, App, Bounds, Context, DismissEvent,
    Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, MouseButton, Pixels,
    Subscription, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::draft_menu::open_draft_menu;
use super::share::{self, Share};
use crate::assets::Icon;
use crate::chat::server_chip::ServerChip;
use crate::sidebar::menus::{open_session_menu, FromHeader, Opener};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{fading, pressable, Fades};
use crate::ui::field::{field, show};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;
use crate::workspace::{head_button, PanelButtons};

pub const HEIGHT: f32 = 44.0;

/// The user wants the chat emptied.
pub struct Clear;

pub struct Header {
    state: Entity<AppState>,
    session: String,
    can_clear: bool,
    /// The server that it runs on, if it runs on one.
    server: Entity<ServerChip>,
    /// They show what is open beside the chat.
    panel: Entity<PanelButtons>,
    sharing: Option<Entity<Share>>,
    /// The title while it is being changed.
    renaming: Option<Renaming>,
    /// Where the title was drawn, for the menu to open below.
    at: Rc<Cell<Bounds<Pixels>>>,
}

struct Renaming {
    field: Entity<InputState>,
    before: Option<FocusHandle>,
    _done: Subscription,
}

impl EventEmitter<Clear> for Header {}

impl Header {
    pub fn new(state: Entity<AppState>, session: &str, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let server = cx.new(|cx| ServerChip::new(state.clone(), session, cx));
        let panel = cx.new(|cx| PanelButtons::new(state.clone(), cx));
        Self {
            state,
            session: session.to_owned(),
            can_clear: false,
            server,
            panel,
            sharing: None,
            renaming: None,
            at: Rc::default(),
        }
    }

    pub fn set_can_clear(&mut self, can_clear: bool, cx: &mut Context<Self>) {
        if self.can_clear != can_clear {
            self.can_clear = can_clear;
            cx.notify();
        }
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.title(cx) else { return };
        let before = window.focused(cx);
        let field = field("", window, cx);
        field.update(cx, |field, cx| {
            field.set_value(title, window, cx);
            field.select_all(window, cx);
        });
        field.read(cx).focus_handle(cx).focus(window, cx);
        let done = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit(window, cx),
            InputEvent::Change | InputEvent::Focus => {}
        });
        self.renaming = Some(Renaming {
            field,
            before,
            _done: done,
        });
        cx.notify();
    }

    fn title(&self, cx: &App) -> Option<String> {
        let session = self.state.read(cx).session(&self.session)?;
        Some(shown_title(session).to_owned())
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let name = renaming.field.read(cx).value().trim().to_owned();
        if !name.is_empty() && Some(&name) != self.title(cx).as_ref() {
            self.state.update(cx, |state, cx| {
                if self.session == draft::ID {
                    let title = Some(name);
                    let change = SessionChange {
                        title,
                        ..SessionChange::default()
                    };
                    state.change_draft(&change, cx);
                } else {
                    state.note("rename", state.vm.rename(&self.session, &name));
                }
            });
        }
        give_back(&renaming, window, cx);
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(renaming) = self.renaming.take() {
            give_back(&renaming, window, cx);
            cx.notify();
        }
    }

    fn share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let share = share::open(&self.state, &self.session, window, cx);
        cx.subscribe(&share, |this, _, _: &DismissEvent, cx| {
            this.sharing = None;
            cx.notify();
        })
        .detach();
        self.sharing = Some(share);
        cx.notify();
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.at.get();
        let at = gpui::point(at.left(), at.bottom() + px(6.0));
        let (header, clears) = (cx.entity(), cx.entity());
        let rename = Box::new(move |window: &mut Window, cx: &mut App| {
            // The menu gives the keyboard back first.
            let header = header.clone();
            window.defer(cx, move |window, cx| {
                header.update(cx, |header, cx| header.rename(window, cx));
            });
        });
        if self.session == draft::ID {
            return open_draft_menu(&self.state, at, rename, window, cx);
        }
        let from = FromHeader {
            rename,
            clear: self.can_clear.then(|| {
                let clear = move |cx: &mut App| clears.update(cx, |_, cx| cx.emit(Clear));
                Box::new(clear) as Box<dyn Fn(&mut App)>
            }),
        };
        open_session_menu(
            &self.state,
            &self.session,
            at,
            Opener::Header(from),
            window,
            cx,
        );
    }
}

fn give_back(renaming: &Renaming, window: &mut Window, cx: &mut App) {
    let has_keyboard = renaming.field.read(cx).focus_handle(cx).is_focused(window);
    if let Some(before) = renaming.before.as_ref().filter(|_| has_keyboard) {
        before.focus(window, cx);
    }
}

fn shown_title(session: &Session) -> &str {
    if session.title.is_empty() {
        "Untitled session"
    } else {
        &session.title
    }
}

/// What keeps a header's line readable over what is scrolled under it.
pub(crate) fn cover(palette: Palette) -> gpui::Div {
    // The design blurs what is under the header. GPUI can't, so the surface
    // covers it, as the design has it for who wants less transparency.
    let card = hsla(palette.theme.color.surface.card);
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .child(div().h(px(34.0)).bg(card))
        .child(div().h(px(10.0)).bg(linear_gradient(
            180.0,
            linear_color_stop(card, 0.0),
            linear_color_stop(card.opacity(0.0), 1.0),
        )))
}

impl Render for Header {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let across = f32::from(window.viewport_size().width);
        let hover = Hover::of("title hover", window, cx);
        let lit = hover.is_on(cx);
        let washed = palette.fg(if lit { 0.06 } else { 0.0 });
        let quick = Duration::from_millis(120);
        let washed = crate::ui::button::faded("title wash", washed, quick, window, cx);
        let fades = Fades {
            rest: palette.dim(),
            hovered: palette.high(),
            background: gpui::transparent_black(),
            duration: quick,
        };
        let title = self.title(cx).unwrap_or_default();
        let name = match &self.renaming {
            Some(renaming) => div()
                .w(px((across * 0.3).clamp(160.0, 420.0)))
                .on_action(cx.listener(|this, _: &crate::shell::Cancel, window, cx| {
                    this.cancel(window, cx);
                }))
                .child(show(&renaming.field, palette, cx))
                .into_any_element(),
            None => titled(
                div()
                    .id("title")
                    .flex()
                    .min_w_0()
                    .max_w(px(across * 0.46))
                    .child(label(title).spacing(-0.01).cut())
                    .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                "Rename session",
            )
            .into_any_element(),
        };
        let chevron = fading("chevron", "Session menu", &fades, window, cx)
            .size(px(20.0))
            .flex_none()
            .rounded(px(5.0))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(icon(Icon::ChevronDown, 14.0))
            .on_click(cx.listener(|this, _, window, cx| this.open_menu(window, cx)));
        let at = self.at.clone();
        let place = gpui::canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
            .absolute()
            .inset_0();
        let title = div()
            .id("chat-title")
            .relative()
            .flex()
            .items_center()
            .min_w_0()
            .h(px(28.0))
            .ml(px(-8.0))
            .pl(px(8.0))
            .pr(px(4.0))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(washed)
            .on_hover(hover.listen())
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(place)
            .child(name)
            .child(chevron);
        // One that isn't started yet has nothing to share.
        let share = (self.session != draft::ID).then(|| {
            let is_open = self.sharing.is_some();
            head_button("Share session", Icon::Share, 16.0, is_open, palette)
                .on_click(cx.listener(|this, _, window, cx| this.share(window, cx)))
        });
        // Nor are there any details of it.
        let state = self.state.read(cx);
        let details = state.session(&self.session).is_some().then(|| {
            let shows = state.remembered.get().shows_details;
            let name = if shows {
                "Hide session details"
            } else {
                "Show session details"
            };
            let state = self.state.clone();
            head_button(name, Icon::List, 16.0, shows, palette).on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state
                        .remembered
                        .update(|kept| kept.shows_details = !kept.shows_details);
                    cx.notify();
                });
            })
        });
        let state = self.state.read(cx);
        let is_open = state.workspaces.is_open_beside(&self.session);
        let is_split = state.panes.is_split() && state.draft().is_none();
        let close = is_split.then(|| {
            let (state, session) = (self.state.clone(), self.session.clone());
            let close = pressable("close pane", "Close pane")
                .justify_center()
                .size(px(22.0))
                .rounded(px(5.0))
                .text_color(palette.low())
                .hover(|close| close.bg(palette.fg(0.08)).text_color(palette.high()))
                .child(icon(Icon::X, 12.0).stroke(2.25))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| state.close_pane(&session, cx));
                });
            titled(close, "Close pane")
        });
        let panel = (!is_open).then(|| self.panel.clone());
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEIGHT))
            // What is scrolled under it isn't pressed through it.
            .occlude()
            .child(cover(palette))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(16.0))
                    .pr(px(10.0))
                    .child(title)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .child(self.server.clone())
                            .children(share)
                            .children(details)
                            .children(panel)
                            .children(close),
                    ),
            )
    }
}
