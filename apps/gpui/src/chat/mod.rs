//! A session's chat (`chat/chat-view.tsx`).

mod agent_login;
mod cards;
mod code;
mod composer;
mod details;
mod draft_menu;
mod given;
pub mod header;
mod in_sight;
pub(crate) mod ink;
pub(crate) mod landing;
pub(crate) mod markdown;
mod memory;
mod menu;
pub mod message;
mod notices;
mod outline;
mod panel;
mod refusal;
mod server_chip;
pub mod server_folders;
mod share;
mod spawn;
mod steps;
pub(crate) mod transcript;
mod turn;
pub mod working;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local};
use fleetify_host::introduction;
use fleetify_host::session_removal::is_terminal_linked;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Subagent, SubagentStatus};
use fleetify_viewmodel::draft::{self, Draft};
use fleetify_viewmodel::workspace::{View, Workspace};
use gpui::{
    canvas, div, prelude::*, px, App, Context, Entity, Focusable as _, Pixels, StyleRefinement,
    Window,
};
use gpui_base::motion::transition;

use crate::state::{AppState, PAGE_GAP};
use crate::theme::palette;
use crate::ui::motion::over;
use crate::ui::strut;
pub(crate) use composer::{Composer, Leaves, Unsent};
use header::{Clear, Header};
use landing::{headline, Landing, Place};
use panel::{DetailsPanel, Shows};
use transcript::TranscriptView;

/// How long the chat takes to make room for the details.
const TAKES: Duration = Duration::from_millis(280);

pub fn bind_keys(cx: &mut App) {
    transcript::bind_keys(cx);
    composer::bind_keys(cx);
}

/// How narrow the chat may get beside its details.
const LEAST: f32 = 280.0;

/// The chat of one session, over the whole page.
pub struct ChatPage {
    state: Entity<AppState>,
    session: String,
    transcript: Entity<TranscriptView>,
    header: Entity<Header>,
    composer: Entity<Composer>,
    /// The draft it is, if its session isn't started yet.
    draft: Option<usize>,
    /// What the draft's chat greets with.
    welcome: String,
    chat: ChatTranscriptVm,
    landing: Landing,
    /// Whether the composer is as high as it was when it was last drawn.
    is_measured: bool,
    composer_height: Rc<Cell<Pixels>>,
    width: f32,
    /// How wide the column is that the messages and the composer are in.
    column: f32,
    /// It is inside of another page, which has a header of its own.
    is_inside: bool,
    /// How wide it is, as one of several that are side by side.
    room: Option<f32>,
    /// The details of its session, while they show.
    details: Option<Entity<DetailsPanel>>,
    /// How many agents the chat's own has started, once that is known.
    agents: Option<usize>,
    /// Its agent looks at the project first, if nothing was said yet.
    _introduction: Option<introduction::Shown>,
}

impl ChatPage {
    /// The chat of an agent that the user dived into on Fleet's map. The
    /// keyboard stays where it is.
    pub fn inside(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = Self::build(state, session, true, window, cx);
        this.transcript
            .update(cx, |transcript, cx| transcript.set_header(false, cx));
        this.composer
            .update(cx, |composer, _| composer.only_leaves());
        this
    }

    pub fn composer_view(&self) -> &Entity<Composer> {
        &self.composer
    }

    pub fn new(
        state: Entity<AppState>,
        session: &str,
        before: Option<Entity<Self>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::build(state, session, false, window, cx);
        let composer = this.composer.clone();
        composer.focus_handle(cx).focus(window, cx);
        // The composer goes on from where the last chat had it.
        if let Some(before) = before.map(|before| before.read(cx)) {
            let is_same_place = this.draft.is_some() && before.draft.is_some();
            let unsent = is_same_place.then(|| before.composer.read(cx).unsent());
            this.landing = before.landing;
            if let Some(unsent) = unsent {
                composer.update(cx, |composer, cx| composer.put_back(unsent, window, cx));
            }
        }
        let unsent = this.state.update(cx, |state, _| state.take_unsent());
        if let Some(unsent) = unsent {
            composer.update(cx, |composer, cx| composer.put_back(unsent, window, cx));
        }
        this
    }

    fn build(
        state: Entity<AppState>,
        session: &str,
        is_inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chat = state.update(cx, |state, cx| state.chat(session, cx));
        let transcript = cx.new(|cx| TranscriptView::new(state.clone(), session, chat.clone(), cx));
        let draft = state.read(cx).draft_number();
        let header = cx.new(|cx| Header::new(state.clone(), session, cx));
        cx.observe(&transcript, |this, transcript, cx| {
            let has_messages = !transcript.read(cx).transcript().messages.is_empty();
            // The backend keeps the messages of a terminal's session.
            let session = this.state.read(cx).session(&this.session);
            let can_clear =
                has_messages && !this.is_landing(cx) && !session.is_some_and(is_terminal_linked);
            this.header
                .update(cx, |header, cx| header.set_can_clear(can_clear, cx));
            this.look_for_agents(cx);
            // Its first message docks the composer.
            if this.landing.is_landed() != this.is_landing(cx) {
                cx.notify();
            }
        })
        .detach();
        if draft.is_some() {
            cx.observe(&state, |this, state, cx| {
                let state = state.read(cx);
                let welcome = state.draft().map(Draft::welcome);
                if let Some(welcome) = welcome.filter(|welcome| *welcome != this.welcome) {
                    this.welcome = welcome;
                    state.greet(&this.chat);
                }
            })
            .detach();
        }
        let composer = cx.new(|cx| {
            Composer::new(
                state.clone(),
                session,
                chat.clone(),
                transcript.clone(),
                window,
                cx,
            )
        });
        cx.observe(&composer, |this, _, cx| {
            this.is_measured = false;
            cx.notify();
        })
        .detach();
        let clears = chat.clone();
        cx.subscribe(&header, move |this, _, _: &Clear, cx| {
            let (chat, runtime) = (clears.clone(), this.state.read(cx).runtime.clone());
            runtime.spawn(async move {
                if let Err(error) = chat.clear().await {
                    tracing::warn!(%error, "couldn't clear a chat");
                }
            });
        })
        .detach();
        let introduction = draft.is_none().then(|| {
            let state = state.read(cx);
            let (chats, remembered) = (state.chats(), &state.remembered);
            introduction::show(&state.vm, chats, remembered, &state.runtime, session)
        });
        Self {
            state,
            session: session.to_owned(),
            transcript,
            header,
            composer,
            draft,
            welcome: String::new(),
            chat,
            landing: Landing::new(Place::of_chat(draft.is_some())),
            agents: None,
            is_measured: false,
            composer_height: Rc::default(),
            width: 0.0,
            column: 0.0,
            is_inside,
            room: None,
            details: None,
            _introduction: introduction,
        }
    }

    /// It is one of several that are side by side, and has so much `room`.
    pub fn set_room(&mut self, room: Option<f32>) {
        self.room = room;
    }

    /// How the details of the session show, if they do: only beside a chat of
    /// its own that has a session.
    fn shows_details(&mut self, cx: &mut Context<Self>) -> Option<Shows> {
        let state = self.state.read(cx);
        let shows = !self.is_inside
            && self.draft.is_none()
            && state.remembered.get().shows_details
            && state.session(&self.session).is_some();
        let has_more = match self.room {
            // One of several has them in a column, if its chat keeps some room.
            Some(room) => room < panel::WIDTH + LEAST,
            None => state.workspaces.is_open(),
        };
        if !shows {
            self.details = None;
            return None;
        }
        if self.details.is_none() {
            let (state, session) = (self.state.clone(), self.session.clone());
            let (transcript, composer) = (self.transcript.clone(), self.composer.clone());
            let panel = cx.new(|cx| DetailsPanel::new(state, &session, transcript, composer, cx));
            cx.observe(&panel, |_, _, cx| cx.notify()).detach();
            self.details = Some(panel);
        }
        Some(if has_more {
            Shows::Floating
        } else {
            Shows::Docked
        })
    }

    /// Whether it is the chat of `session`, or of the draft `draft`.
    pub fn is_of(&self, session: &str, draft: Option<usize>) -> bool {
        self.session == session && self.draft == draft
    }

    /// Whether nothing was said yet: the composer is in the middle of the
    /// page then (`landing-layout.ts`).
    fn is_landing(&self, cx: &App) -> bool {
        let transcript = self.transcript.read(cx).transcript();
        self.draft.is_some() && draft::is_landing(transcript)
    }

    /// Escape was pressed. False when it means nothing to the chat.
    pub fn escape(&self, cx: &mut App) -> bool {
        self.composer.update(cx, |composer, cx| composer.escape(cx))
    }

    /// The composer. It is drawn anew only when something of it changed: what
    /// moves all the time lies over it.
    fn composer(&mut self, scale: f32) -> impl IntoElement {
        let height = self.composer_height.clone();
        if std::mem::replace(&mut self.is_measured, true) {
            let whole = StyleRefinement::default().size_full();
            // GPUI starts a view that it caches on a whole pixel. The composer
            // stands on its end, so it gets the rest of the first one too.
            let whole_height = (f32::from(height.get()) * scale).ceil() / scale;
            return div()
                .relative()
                .flex_none()
                .flex()
                .w_full()
                .child(strut(f32::from(height.get()), scale))
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(whole_height))
                        .child(self.composer.clone().cached(whole)),
                );
        }
        let transcript = self.transcript.clone();
        let measured = canvas(
            move |bounds, window, _| {
                if height.replace(bounds.size.height) != bounds.size.height {
                    window.on_next_frame(move |_, cx| {
                        transcript.update(cx, |transcript, cx| transcript.room_changed(cx));
                    });
                }
            },
            |_, (), _, _| (),
        );
        div()
            .relative()
            .flex_none()
            .w_full()
            .child(measured.absolute().inset_0())
            .child(self.composer.clone())
    }
}

impl ChatPage {
    /// Opens the run of an agent that begins to work, beside the chat.
    fn look_for_agents(&mut self, cx: &mut Context<Self>) {
        let agents = {
            let now = self.transcript.read(cx).transcript();
            let is_agent = |one: &&Arc<Subagent>| one.kind.as_deref() != Some("local_bash");
            now.subagents
                .iter()
                .filter(is_agent)
                .cloned()
                .collect::<Vec<_>>()
        };
        let before = self.agents.replace(agents.len());
        let last = agents.last();
        let works = last.is_some_and(|one| one.status == SubagentStatus::Running);
        let begins = works && before.is_some_and(|before| before < agents.len());
        if begins && !self.is_inside {
            self.state.update(cx, |state, cx| {
                let open = |workspace: &mut Workspace| workspace.open(View::Agent);
                state.change_beside(&self.session, open, cx);
            });
        }
    }
}

impl Render for ChatPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = {
            let state = self.state.read(cx);
            let sidebar = if state.sidebar_open && !state.has_wide_workspace() {
                state.sidebar_width
            } else {
                0.0
            };
            let whole = f32::from(window.viewport_size().width);
            let beside = whole - sidebar - PAGE_GAP - state.workspace_takes;
            self.room.unwrap_or(beside)
        };
        let shows = self.shows_details(cx);
        let taken = if shows == Some(Shows::Docked) {
            panel::WIDTH
        } else {
            0.0
        };
        let taken = transition("details", taken, over(TAKES, easing::SNAP), window, cx);
        let page = (page - taken).max(0.0);
        self.transcript
            .update(cx, |transcript, cx| transcript.set_width(page, cx));
        let is_landing = self.is_landing(cx);
        let landing = self.landing.now(Place::of_chat(is_landing), window, cx);
        let width = landing.composer_room(page);
        let column = ink::column(self.state.read(cx).reads().style);
        if (self.width, self.column) != (width, column) {
            (self.width, self.column) = (width, column);
            self.is_measured = false;
            self.composer
                .update(cx, |composer, cx| composer.set_width(width, column, cx));
        }
        let palette = palette(window, cx);
        let composer = self.composer.read(cx);
        let (mark, wave) = (composer.mark(), composer.wave());
        let whole = StyleRefinement::default().size_full();
        let transcript = (landing.docked > 0.0 && !is_landing).then(|| {
            landing::share(landing.transcript())
                .w_full()
                .overflow_hidden()
                .child(self.transcript.clone().cached(whole))
        });
        let high = window.viewport_size().height;
        let details = shows.zip(self.details.clone()).map(|(shows, panel)| {
            // The title bar is over the page.
            let most = (high - px(160.0 + crate::title_bar::HEIGHT)).max(px(200.0));
            panel.update(cx, |panel, cx| panel.draw(shows, most, window, cx))
        });
        let is_docked = shows == Some(Shows::Docked);
        let title = is_docked.then(|| panel::title(palette));
        let (docked, floating) = if is_docked {
            (details, None)
        } else {
            (None, details)
        };
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .pr(px(taken))
            .children(landing.above(headline(palette, cx)).into_iter().flatten())
            .children(transcript)
            .child(self.composer(window.scale_factor()))
            .children(landing.below())
            .child(mark)
            .child(wave)
            .children(docked)
            .children((!self.is_inside).then(|| self.header.clone()))
            .children(title)
            .children(floating)
    }
}

/// When something was, as the chat says it: `Dec 24, 2026, 10:05 AM`.
fn when(timestamp: &str) -> Option<String> {
    let at = DateTime::parse_from_rfc3339(timestamp).ok()?;
    let here = at.with_timezone(&Local);
    Some(here.format("%b %-d, %Y, %I:%M %p").to_string())
}
