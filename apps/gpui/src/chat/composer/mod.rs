//! The composer under a session's chat (`chat/chat-input.tsx`): the field, what
//! goes with a message, and what the agent asks of the user.

mod asks;
mod branches;
mod card;
mod choices;
mod dictation;
mod field;
mod files;
mod help;
mod hub;
mod menus;
mod moving;
mod picking;
mod presence;
mod prompts;
mod pull_dialog;
mod pulls;
mod reach;
mod review_dialog;
mod run_panel;
mod sending;
pub(in crate::chat) mod servers;
pub(super) mod setup;
mod starting;
mod tray;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_client::protocol::PluginCommand;
use fleetify_viewmodel::chat::asking::Answering;
use fleetify_viewmodel::chat::composer::{voice, Does, Presence, Sent, Typing};
use fleetify_viewmodel::chat::limits::Limits;
use fleetify_viewmodel::chat::turns::Style;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Transcript};
use fleetify_viewmodel::sessions::list::{folder_name, open_elsewhere};
use fleetify_viewmodel::steps::Names;
use fleetify_viewmodel::tour::Spot;
use gpui::{
    canvas, div, prelude::*, px, relative, App, Bounds, Context, Entity, ExternalPaths,
    FocusHandle, Focusable, KeyBinding, Pixels, Subscription, Task, Window,
};
use gpui_base::input::{InputEvent, TextareaState};

use crate::chat::ink::column;
use crate::chat::transcript::{Compose, TranscriptView};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::strut;
use crate::ui::text::label;

use asks::{Asking, Own};
use branches::Branches;
use card::Card;
use choices::Choices;
use dictation::{Dictation, Wave};
use files::Added;
use hub::Hub;
use menus::Menu;
use picking::Picking;
use presence::{Mark, Place};
use run_panel::RunPanel;
use servers::Attaching;
use setup::Setup;

pub use hub::Leaves;

/// What is free at each side of it at the least, and under it.
const SIDE: f32 = 16.0;
/// How long the field says how long a turn took.
const SAYS_DONE: Duration = Duration::from_secs(5);
/// How often to look when a window of a plan starts over.
const LOOKS_AT_LIMITS: Duration = Duration::from_secs(60);

gpui::actions!(
    composer,
    [
        /// Has the agent write the draft better.
        Enhance
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-i", Enhance, Some("Composer"))]);
}

/// A message that didn't go out yet.
pub struct Unsent {
    text: String,
    files: Vec<Added>,
}

/// What is open over the composer, besides what is picked from while typing.
enum Open {
    Run(RunPanel),
    Menu(Menu),
    /// What the agent does and did, over its mark.
    Agent(Card),
}

/// What became of the last draft that was to be written better.
#[derive(Default)]
enum Enhanced {
    #[default]
    No,
    Underway,
    /// What to say about it, or about a prompt that wasn't sent.
    Says(gpui::SharedString),
    /// It took the place of this one.
    Instead(String),
}

pub struct Composer {
    state: Entity<AppState>,
    session: String,
    chat: ChatTranscriptVm,
    transcript: Entity<TranscriptView>,
    /// The chat when this last looked at it.
    seen: Transcript,
    choices: Choices,
    /// How wide it is, in the page and without what is free at its sides.
    width: f32,

    field: Entity<TextareaState>,
    /// What is in the field, and where the caret is.
    text: String,
    caret: usize,
    sent: Sent,
    files: Vec<Added>,
    /// The files mentioned with the popup.
    mentioned: Vec<String>,
    /// It goes out when the turn that runs ends.
    queued: Option<Unsent>,
    /// That one begins with a saved prompt, from which no command is read.
    queues_prompt: bool,
    dragging: bool,

    mark: Entity<Mark>,
    place: Place,
    /// What the agent is at, and what the empty field says.
    says: (Presence, String),
    /// How often that changed.
    spoke: usize,
    /// When the turn that runs began.
    began: Option<Instant>,
    /// How long the one took that ended just now, in milliseconds.
    done_in: Option<i64>,
    forgets_done: Task<()>,

    answering: Option<Answering>,
    own: Option<Own>,
    asking: Option<Asking>,
    /// Hears the shortcuts that answer it.
    _hears: Option<Subscription>,

    picking: Option<Picking>,
    /// Where the "@" is whose popup the user closed.
    dismissed: Option<usize>,
    open: Option<Open>,
    /// Where the button is that opened it.
    opener: Rc<Cell<Bounds<Pixels>>>,
    plugins: Arc<Vec<PluginCommand>>,

    enhanced: Enhanced,
    forgets_enhanced: Task<()>,

    dictation: Dictation,

    /// What goes on in the menu of the servers.
    attaching: Attaching,

    /// What the session is going to work in, until it is started.
    setup: Option<Entity<Setup>>,
    /// Nothing was said yet in the chat of a session that is there already.
    is_unset: bool,
    /// The warning that is being written into the chat.
    _warns: Task<()>,

    branches: Branches,
    /// What it has more of under Fleet's map.
    hub: Option<Hub>,
    /// The limits when this last looked for others.
    limited: Option<Limits>,
    /// Escape goes back to Fleet's map: it neither stops the agent nor says no.
    only_leaves: bool,
}

impl Composer {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        chat: ChatTranscriptVm,
        transcript: Entity<TranscriptView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = field::new(window, cx);
        cx.subscribe_in(&field, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.typed(cx);
            }
        })
        .detach();
        cx.observe(&field, |this, _, cx| this.caret_moved(cx))
            .detach();
        cx.observe_in(&transcript, window, |this, _, window, cx| {
            this.look_at_chat(window, cx);
        })
        .detach();
        cx.subscribe_in(
            &transcript,
            window,
            |this, _, asked: &Compose, window, cx| {
                this.take_in(&asked.0, window, cx);
            },
        )
        .detach();
        cx.observe_in(&state, window, |this, state, window, cx| {
            let mine = |(session, _): &mut (String, String)| *session == this.session;
            let words = state.update(cx, |state, _| state.for_composer.take_if(mine));
            if let Some((_, words)) = words {
                this.put_in_heard(&words, window, cx);
            }
            let mine = |session: &mut String| *session == this.session;
            if state
                .update(cx, |state, _| state.to_move.take_if(mine))
                .is_some()
            {
                this.pick_place(window, cx);
            }
            // The settings take the window's place, and what is open here goes.
            if state.read(cx).is_covered() {
                this.open = None;
            }
            this.look_at_choices(cx);
            this.look_at_voice(false, cx);
            this.look_at_limits(cx);
        })
        .detach();
        // Their windows start over as time goes by.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(LOOKS_AT_LIMITS).await;
            if this.update(cx, Self::look_at_limits).is_err() {
                return;
            }
        })
        .detach();
        let overlays = state.read(cx).overlays.clone();
        cx.observe(&overlays, |this, _, cx| {
            // What is open over it goes under a dialog.
            if this.open.is_some() {
                cx.notify();
            }
        })
        .detach();
        let remote = state.read(cx).remote.clone();
        cx.observe(&remote, |this, _, cx| {
            // They may let the session do more now, or less.
            this.look_at_choices(cx);
            cx.notify();
        })
        .detach();
        // The servers that need the user are in the "…".
        let mcp = state.read(cx).mcp.clone();
        cx.observe(&mcp, |_, _, cx| cx.notify()).detach();
        mcp.update(cx, |mcp, cx| mcp.read_quietly(cx));
        let models = state.read(cx).voice.clone();
        cx.observe(&models, |this, _, cx| this.look_at_voice(false, cx))
            .detach();
        // One may have been put there while the user was elsewhere.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.look_at_voice(true, cx);
                this.branches.look_again();
            }
        })
        .detach();
        let place = Place::default();
        let mark = cx.new(|_| Mark::new(place.clone()));
        let mut this = Self {
            session: session.to_owned(),
            chat,
            transcript,
            seen: Transcript::default(),
            choices: Choices::default(),
            width: column(Style::Clean),
            field,
            text: String::new(),
            caret: 0,
            sent: Sent::default(),
            files: Vec::new(),
            mentioned: Vec::new(),
            queued: None,
            queues_prompt: false,
            dragging: false,
            mark,
            place,
            says: Default::default(),
            spoke: 0,
            began: None,
            done_in: None,
            forgets_done: Task::ready(()),
            answering: None,
            own: None,
            asking: None,
            _hears: None,
            picking: None,
            dismissed: None,
            open: None,
            opener: Rc::default(),
            plugins: Arc::default(),
            enhanced: Enhanced::No,
            forgets_enhanced: Task::ready(()),
            dictation: Dictation::new(cx),
            attaching: Attaching::default(),
            limited: None,
            setup: None,
            is_unset: false,
            _warns: Task::ready(()),
            branches: Branches::default(),
            hub: None,
            only_leaves: false,
            state,
        };
        this.look_at_choices(cx);
        this.look_at_voice(false, cx);
        this.look_at_chat(window, cx);
        this.speak(cx);
        this.ask_for_plugins(cx);
        if this.choices.is_draft() && !this.is_new_fleet() {
            let setup = cx.new(|cx| Setup::new(this.state.clone(), window, cx));
            cx.observe(&setup, |_, _, cx| cx.notify()).detach();
            this.setup = Some(setup);
        }
        this
    }

    /// Draws the limits anew, if they are others.
    fn look_at_limits(&mut self, cx: &mut Context<Self>) {
        let now = self.limits(cx);
        if self.limited != now {
            self.limited = now;
            cx.notify();
        }
    }

    /// What moves all the time, to lay over this.
    pub fn mark(&self) -> Entity<Mark> {
        self.mark.clone()
    }

    /// What moves while it listens, to lay over this.
    pub fn wave(&self) -> Entity<Wave> {
        self.dictation.wave()
    }

    /// Takes the width of the page it is in, and of the column in that.
    pub fn set_width(&mut self, page: f32, column: f32, cx: &mut Context<Self>) {
        let width = (page - 2.0 * SIDE).min(column);
        if self.width != width {
            self.width = width;
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// What was written, and the files that were added to it.
    pub fn unsent(&self) -> Unsent {
        Unsent {
            text: self.text.clone(),
            files: self.files.clone(),
        }
    }

    /// Whether something of the user's would go with it: what they write, say
    /// or have queued.
    pub fn holds_something(&self) -> bool {
        !self.is_empty() || self.queued.is_some() || self.is_dictating()
    }

    /// Whether the user types in it.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.focus_handle(cx).is_focused(window)
    }

    fn has_text(&self) -> bool {
        !self.text.trim().is_empty()
    }

    /// Whether the agent waits for a yes or no: nothing else goes out then.
    pub fn chat(&self) -> &ChatTranscriptVm {
        &self.chat
    }

    fn is_locked(&self) -> bool {
        self.seen.permission.is_some()
    }

    /// Takes what changed in the chat.
    fn look_at_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.transcript.read(cx).transcript();
        if is_same(&self.seen, now) {
            return;
        }
        let now = now.clone();
        let before = std::mem::replace(&mut self.seen, now);

        let (ran, runs) = (before.turn.running, self.seen.turn.running);
        if runs && !ran {
            self.began = Some(Instant::now());
            self.done_in = None;
        }
        if !runs {
            if let Some(began) = self.began.take() {
                self.done_in = i64::try_from(began.elapsed().as_millis()).ok();
                self.forgets_done = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SAYS_DONE).await;
                    let _ = this.update(cx, |this, cx| {
                        this.done_in = None;
                        this.speak(cx);
                    });
                });
            }
        }
        self.look_at_place(window, cx);
        self.look_at_work(cx);
        self.look_at_questions(window, cx);
        self.look_at_permission(window, cx);
        // It stays there until the core has carried out `draft_taken`.
        let refused = self.seen.draft.clone();
        if let Some(draft) = refused.filter(|_| !same_arc(&before.draft, &self.seen.draft)) {
            self.put_back_refused(&draft, window, cx);
            self.chat.draft_taken();
        }
        if !runs {
            self.send_queued(window, cx);
        }
        if !same_arc(&before.models, &self.seen.models) {
            self.look_at_choices(cx);
        }
        let is_seen = ran != runs
            || before.context != self.seen.context
            || !Arc::ptr_eq(&before.messages, &self.seen.messages)
            || !same_arc(&before.permission, &self.seen.permission)
            || !same_arc(&before.questions, &self.seen.questions);
        if is_seen {
            cx.notify();
        }
        self.speak(cx);
    }

    /// Finds the words for what the agent is at.
    fn speak(&mut self, cx: &mut Context<Self>) {
        let says = {
            let state = self.state.read(cx);
            let row = self.choices.session();
            let folder = row.map(|session| folder_name(&session.project_path));
            let server = |slug: &str| state.server_name(&self.session, slug);
            let agent = |id: &str| state.session(id).map(|session| session.title.clone());
            let typing = Typing {
                has_text: self.has_text(),
                folder: folder.filter(|folder| !folder.is_empty()),
                done_in: self.done_in,
                is_draft: self.choices.is_draft(),
                is_fleet: self.hub.is_some(),
            };
            let names = Names {
                server: &server,
                agent: &agent,
            };
            voice(&self.seen, typing, names)
        };
        if self.says == says {
            return;
        }
        if self.says.1 != says.1 {
            self.spoke += 1;
        }
        self.mark.update(cx, |mark, cx| mark.show(says.0, cx));
        self.show_in_card(says.0, cx);
        self.says = says;
        cx.notify();
    }

    /// It is on the page of an agent that the user dived into.
    pub fn only_leaves(&mut self) {
        self.only_leaves = true;
    }

    /// Escape was pressed. False when there is nothing for it to do here.
    pub fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.hub.is_some() {
            return self.escape_here(cx);
        }
        if self.dismiss_picking(cx) || self.stop_naming(cx) || self.close_open(cx) {
            return true;
        }
        let setup = self.setup.as_ref();
        if setup.is_some_and(|setup| setup.update(cx, |setup, cx| setup.close(cx))) {
            return true;
        }
        if self.only_leaves {
            cx.emit(Leaves);
            return false;
        }
        let runs = self.seen.turn.running;
        let asks = self.asking.is_some();
        // The stop first: after a no the agent would go on for a moment.
        if runs {
            self.chat.stop();
        }
        self.deny(cx);
        asks || runs
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

/// Whether nothing of the chat that the composer goes by is different.
fn is_same(one: &Transcript, other: &Transcript) -> bool {
    one.turn == other.turn
        && one.context == other.context
        && Arc::ptr_eq(&one.messages, &other.messages)
        && Arc::ptr_eq(&one.answer, &other.answer)
        && Arc::ptr_eq(&one.calls, &other.calls)
        && Arc::ptr_eq(&one.commands, &other.commands)
        && same_arc(&one.permission, &other.permission)
        && same_arc(&one.questions, &other.questions)
        && same_arc(&one.models, &other.models)
        && same_arc(&one.draft, &other.draft)
}

fn same_arc<T>(one: &Option<Arc<T>>, other: &Option<Arc<T>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (one, other) => one.is_none() && other.is_none(),
    }
}

/// Notes where the element is that this goes into.
fn noted(at: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    let at = at.clone();
    canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
        .absolute()
        .inset_0()
}

impl Composer {
    fn drop_hint(&self, palette: Palette) -> Option<impl IntoElement> {
        self.dragging.then(|| {
            div()
                .flex()
                .justify_center()
                .m(px(8.0))
                .p(px(16.0))
                .rounded(px(9.0))
                .border(px(1.5))
                .border_dashed()
                .border_color(palette.fg(0.18))
                .text_size(px(13.0))
                .text_color(palette.low())
                .child(label("Drop files here"))
        })
    }

    /// The field, with the mark before it and the buttons after it.
    fn row(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let does = self.does();
        let arrow = self.arrow_width(does == Does::Listen, window, cx);
        let room = arrow + self.servers_width(window, cx) + self.reach_width(palette, window);
        let field = self.field(room, palette, window, cx);
        let is_here = self.hub.is_none();
        let tools = is_here.then(|| self.tools(palette, window, cx));
        let primary = self.primary(does, palette, window, cx);
        let primary = self.with_microphones(primary, arrow, palette, window, cx);
        let presence = self.presence(palette, window, cx);
        div()
            .flex()
            .items_end()
            .gap(px(2.0))
            .p(px(8.0))
            .child(presence)
            .child(field)
            .children(tools)
            .child(primary)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_naming(window, cx);
        let palette = palette(window, cx);
        let line = if self.dragging {
            palette.fg(0.3)
        } else {
            hsla(palette.theme.color.border.control)
        };
        let chips = self.chips(self.width, palette, cx);
        let question = self.question_panel(palette, window, cx);
        let permission = self.permission_panel(palette, window, cx);
        let unit = div()
            .w_full()
            .rounded(px(12.0))
            .border_1()
            .border_color(line)
            .when(self.dragging, |unit| unit.border_dashed())
            .bg(hsla(palette.theme.color.surface.sidebar))
            .on_drag_move(
                cx.listener(|this, event: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                    let over = event.bounds.contains(&event.event.position);
                    if this.dragging != over {
                        this.dragging = over;
                        cx.notify();
                    }
                }),
            )
            .on_file_drop_exit(cx.listener(|this, _, _, cx| {
                this.dragging = false;
                cx.notify();
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.dragging = false;
                this.dropped(paths, cx);
                cx.notify();
            }))
            .map(|unit| {
                let row = self.row(palette, window, cx);
                let hub_row = self.hub_row(palette, window, cx);
                let tray = self.tray(palette, window, cx);
                let bar = self.hub.as_ref().and_then(Hub::docked).cloned();
                let is_docked = bar.is_some();
                let filled = |unit: gpui::Div| {
                    unit.children(bar)
                        .children(chips)
                        .children(self.drop_hint(palette))
                        .child(question)
                        .child(permission)
                        .child(row)
                        .children(hub_row)
                };
                if !is_docked {
                    return filled(unit).child(tray);
                }
                // What is drawn last is over the rest, so the shadow falls on
                // the tray, and on the edge if that isn't a border.
                let raised = self.raised(div().w_full(), palette);
                let sidebar = hsla(palette.theme.color.surface.sidebar);
                let tray = div().rounded_b(px(11.0)).bg(sidebar).child(tray);
                unit.flex()
                    .flex_col_reverse()
                    .when(!self.dragging, |unit| unit.border_0().p(px(1.0)).bg(line))
                    .child(tray)
                    .child(filled(raised))
            });
        let over = self.over(palette, window, cx);
        let planned = self.planned(palette, window, cx);
        div()
            .key_context("Composer")
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .px(px(SIDE))
            .pb(px(SIDE))
            .map(|composer| self.with_keys(composer, cx))
            // What opens over the unit lies over it.
            .children(planned.map(|planned| div().w(px(self.width)).child(planned)))
            .children(self.elsewhere(palette))
            .child(
                div()
                    .relative()
                    .w(px(self.width))
                    .child(self.state.read(cx).spots.mark(Spot::Composer))
                    .children(self.hub.as_ref().map(|hub| hub.placed(cx)))
                    .children(self.setup.clone())
                    .child(unit)
                    .children(over),
            )
    }
}

impl Composer {
    /// Says that the session is open outside the app
    /// (`chat/external-status-line.tsx`).
    fn elsewhere(&self, palette: Palette) -> Option<impl IntoElement> {
        let says = open_elsewhere(self.choices.session()?)?;
        Some(
            div()
                .flex()
                .w(px(self.width))
                .px(px(4.0))
                .pb(px(6.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.low())
                .child(label(says).cut()),
        )
    }

    /// What is open over the unit.
    fn over(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let shown = self
            .picking(palette, cx)
            .or_else(|| self.run_panel(palette, window, cx))
            .or_else(|| self.card(palette, window, cx))
            .or_else(|| self.servers_menu(palette, window, cx))
            .or_else(|| self.sandbox_menu(palette, window, cx))
            .or_else(|| self.mode_menu(palette, window, cx))?;
        let above = div().absolute().left_0().right_0().bottom(relative(1.0));
        Some(above.child(shown))
    }
}

/// A box of `height`, which may be parts of a pixel, to fill.
fn tall(height: f32, palette: Palette) -> gpui::Div {
    div().relative().flex().child(strut(height, palette.scale))
}
