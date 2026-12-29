//! The composer of a chat: what is typed, what goes with it, and what
//! the agent asks of the user.
//!
//! Swift calls all of it from its main thread. What comes from elsewhere, a
//! found file say, waits until Swift looks, so nothing changes under a word that
//! is being typed.

use std::future::{poll_fn, Future as _};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use fleetify_client::protocol::{Attachment, FoundFile, PluginCommand, SavedPrompt, Session};
use fleetify_client::{Client, ClientError};
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::voice::capture::VoiceDevice;
use fleetify_host::branches::SessionBranches;
use fleetify_host::github::GitHubSetup;
use fleetify_host::mcp_servers::McpStore;
use fleetify_host::remote_servers::RemoteServers;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::voice::WhisperModels;
use fleetify_viewmodel::agents::{AgentsVm, Lineup};
use fleetify_viewmodel::chat::asking::Answering;
use fleetify_viewmodel::chat::composer::{voice, Does, File, Moment, Presence, Sent, Typing};
use fleetify_viewmodel::chat::element::Element;
use fleetify_viewmodel::chat::turns::Reads;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm, EnhanceError, Transcript};
use fleetify_viewmodel::mentions::marked;
use fleetify_viewmodel::sessions::list::{folder_name, open_elsewhere};
use fleetify_viewmodel::sessions::{SessionListVm, Sessions};
use fleetify_viewmodel::steps::Names;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::JoinHandle;
use tokio::time::sleep;

use crate::draft::Drafting;
use crate::fleet::FleetMap;
use crate::updates::Updates;
use asking::Asking;
use choices::Choices;
use dictating::Dictation;
use files::Added;
use picking::Picking;
use sending::{Enhanced, Unsent};
use servers::Attaching;
use state::{ComposerChoices, ComposerEffect, ComposerState, ComposerText};

mod asking;
mod branches;
pub(crate) mod card;
mod choices;
mod details;
mod dictating;
mod files;
pub(crate) mod hub;
mod limits;
mod picking;
mod prompts;
pub(crate) mod sending;
pub(crate) mod servers;
pub(crate) mod state;
mod units;

/// How long the field says how long a turn took.
const SAYS_DONE: Duration = Duration::from_secs(5);

/// The composer of a chat, for as long as a window shows it. A command takes
/// effect at once: look at it afterwards.
#[derive(uniffi::Object)]
pub struct Composer {
    now: Mutex<Now>,
    links: Links,
}

/// What the composer talks to.
#[derive(Clone)]
pub(crate) struct Links {
    pub chat: ChatTranscriptVm,
    /// All chats that were open.
    pub chats: ChatsVm,
    /// The session that the first message starts, if the chat is of one that
    /// isn't started yet.
    pub draft: Option<Arc<Drafting>>,
    /// The map that it stands under. The chat is Fleet's own then.
    pub map: Option<Arc<FleetMap>>,
    pub sessions: SessionListVm,
    pub agents: AgentsVm,
    /// The servers attached to the session, once they were asked for.
    pub servers: watch::Sender<Vec<Attachment>>,
    /// The user's servers.
    pub remote: RemoteServers,
    pub client: Client,
    pub mcp: McpStore,
    pub github: GitHubSetup,
    /// Where the settings are.
    pub services: Arc<dyn DesktopHost>,
    /// The settings of dictation, and what it can work with.
    pub remembered: UiStateStore,
    pub whisper: WhisperModels,
    pub runtime: Handle,
    /// How the user wants to read the chats.
    pub reads: watch::Receiver<Reads>,
}

/// The composer as it is.
struct Now {
    links: Links,
    door: Door,
    came: mpsc::UnboundedReceiver<Came>,

    /// The chat and the rest when this last looked at them.
    seen: Transcript,
    sessions: Sessions,
    servers: Vec<Attachment>,
    choices: Choices,
    /// Counts how often what there is to pick from changed.
    choices_number: u64,

    text: String,
    /// In bytes, as every place in here.
    caret: usize,
    /// The field doesn't hold `text` yet.
    is_written: bool,
    sent: Sent,
    files: Vec<Added>,
    /// How many files there ever were: each has a number.
    files_seen: u64,
    /// The files mentioned with the popup.
    mentioned: Vec<String>,
    /// It goes out when the turn that runs ends.
    queued: Option<Unsent>,
    /// That one begins with a saved prompt, from which no command is read.
    queues_prompt: bool,

    /// When the turn that runs began.
    began: Option<Instant>,
    /// How long the one took that ended just now, in milliseconds, and until
    /// when to say so.
    done_in: Option<(i64, Instant)>,

    answering: Option<Answering>,
    asking: Option<Asking>,
    /// The questions in a message of Fleet's that are done with.
    done_with: Option<String>,

    picking: Option<Picking>,
    /// Where the "@" is whose popup the user closed.
    dismissed: Option<usize>,
    plugins: Vec<PluginCommand>,

    enhanced: Enhanced,
    dictation: Dictation,
    branches: Option<Arc<SessionBranches>>,
    effects: Vec<ComposerEffect>,
    /// What goes on with the attached servers.
    attaching: Attaching,
    /// What the card said last that the agent did.
    counted: Option<card::Counted>,
}

/// What comes from elsewhere.
enum Came {
    Files(Vec<File>),
    /// What was found for the words `typed` after an "@".
    Found {
        typed: String,
        files: Vec<FoundFile>,
    },
    Plugins(Vec<PluginCommand>),
    /// What became of the draft that was to be written better.
    Enhanced {
        draft: String,
        written: Result<String, EnhanceError>,
    },
    /// The saved prompts, to send the one called `name`.
    Prompts {
        name: String,
        read: Result<Vec<SavedPrompt>, ClientError>,
    },
    Microphones(Vec<VoiceDevice>),
    /// The servers that the session has from now on, or why it hasn't.
    Attached(Result<Vec<Attachment>, String>),
}

/// Where what comes is left, and whoever waits is told.
#[derive(Clone)]
struct Door {
    came: mpsc::UnboundedSender<Came>,
    changed: watch::Sender<()>,
    /// There are other branches to follow.
    other_branches: Arc<Notify>,
}

impl Door {
    fn leave(&self, what: Came) {
        // Nobody is there any more once the composer is gone.
        let _ = self.came.send(what);
        self.knock();
    }

    /// Has the composer looked at once more.
    fn knock(&self) {
        self.changed.send_replace(());
    }

    /// Has the composer looked at once more, after `wait`.
    fn knock_after(&self, wait: Duration, runtime: &Handle) {
        let changed = self.changed.clone();
        runtime.spawn(async move {
            sleep(wait).await;
            changed.send_replace(());
        });
    }
}

impl Composer {
    pub(crate) fn new(links: Links) -> Self {
        let (tell, came) = mpsc::unbounded_channel();
        let changed = match (&links.draft, &links.map) {
            (Some(draft), _) => draft.changed(),
            (None, Some(map)) => map.own.changed(),
            (None, None) => watch::Sender::new(()),
        };
        let door = Door {
            came: tell,
            // What changes of the draft, or on the map, changes the composer
            // too, and the other way round.
            changed,
            other_branches: Arc::default(),
        };
        let mut now = Now {
            links: links.clone(),
            door,
            came,
            seen: Transcript::default(),
            sessions: Sessions::default(),
            servers: Vec::new(),
            choices: Choices::default(),
            choices_number: 0,
            text: String::new(),
            caret: 0,
            is_written: false,
            sent: Sent::default(),
            files: Vec::new(),
            files_seen: 0,
            mentioned: Vec::new(),
            queued: None,
            queues_prompt: false,
            began: None,
            done_in: None,
            answering: None,
            asking: None,
            done_with: None,
            picking: None,
            dismissed: None,
            plugins: Vec::new(),
            enhanced: Enhanced::default(),
            dictation: Dictation::default(),
            branches: None,
            effects: Vec::new(),
            attaching: Attaching::default(),
            counted: None,
        };
        now.look_at_voice();
        if let Some(unsent) = links.draft.as_ref().and_then(|draft| draft.take_unsent()) {
            now.put_back(unsent);
        }
        Self {
            now: Mutex::new(now),
            links,
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        // Whole between any two calls, whoever panicked with it.
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl Composer {
    /// Tells whenever there may be something new to look at.
    pub fn subscribe(self: Arc<Self>) -> Arc<ComposerUpdates> {
        let changed = self.now().door.changed.subscribe();
        let branches = ComposerUpdates::follow_branches(Arc::downgrade(&self));
        let looks_at_branches = self.links.runtime.spawn(branches);
        let looks_at_models = self.links.runtime.spawn(self.models_change());
        let looks_at_servers = self.links.runtime.spawn(self.servers_change());
        let looks_at_limits = self.links.runtime.spawn(self.limits_change());
        Arc::new(ComposerUpdates {
            chat: Updates::of(self.links.chat.transcript()),
            sessions: Updates::of(self.links.sessions.sessions()),
            lineup: Updates::of(self.links.agents.lineup()),
            others: Mutex::new((self.links.servers.subscribe(), changed)),
            looks_at_branches,
            looks_at_models,
            looks_at_servers,
            looks_at_limits,
        })
    }

    /// The composer as it is now. What it is told in `effects` and `written` it
    /// is told once.
    pub fn look(&self) -> ComposerState {
        self.now().look()
    }

    /// What there is to pick from, when `ComposerState::choices_number` is
    /// another.
    pub fn choices(&self) -> ComposerChoices {
        self.now().shown_choices()
    }

    /// The field holds `text`, with the caret at `caret`, in UTF-16 units.
    pub fn typed(&self, text: String, caret: usize) {
        self.now().typed(text, caret);
    }

    /// Puts words where the caret is.
    pub fn put_in(&self, words: &str) {
        self.now().put_in_heard(words);
    }

    /// Enter: picks, answers, sends, queues or stops.
    pub fn enter(&self) {
        let mut now = self.now();
        if !now.pick_here() {
            now.submit();
        }
    }

    /// The button: answers, sends, queues or stops.
    pub fn submit(&self) {
        let mut now = self.now();
        if now.does() == Does::Stop {
            now.links.chat.stop();
        } else {
            now.submit();
        }
    }

    /// Tab, to pick. False when there is nothing to pick.
    pub fn tab(&self) -> bool {
        self.now().pick_here()
    }

    /// Shift and Tab: picks, or goes to the next mode. False when there is
    /// neither.
    pub fn back_tab(&self) -> bool {
        let mut now = self.now();
        now.pick_here() || now.next_mode()
    }

    /// The arrow up or down, with only a caret in the field: goes to another one
    /// to pick, or to another message sent. False when it is the field's.
    pub fn arrow(&self, up: bool) -> bool {
        let mut now = self.now();
        let by = if up { -1 } else { 1 };
        now.pick_other(by) || if up { now.earlier() } else { now.later() }
    }

    /// Picks the row `row` of the popup.
    pub fn pick(&self, row: usize) {
        self.now().pick(row);
    }

    /// The pointer is on the row `row` of the popup.
    pub fn point_at(&self, row: usize) {
        if let Some(picking) = &mut self.now().picking {
            picking.on = row;
        }
    }

    /// Escape, to close the popup. False when none shows.
    pub fn dismiss(&self) -> bool {
        self.now().dismiss()
    }

    /// Escape, to stop the agent and say no to what it asks. False when there is
    /// neither.
    pub fn stop(&self) -> bool {
        self.now().stop()
    }

    /// Starts to mention a file at the caret.
    pub fn mention(&self) {
        self.now().mention();
    }

    /// Starts a slash command.
    pub fn command(&self) {
        self.now().command();
    }

    /// Adds text that another part of the chat has.
    pub fn take_in(&self, text: String) {
        self.now().take_in(&text);
    }

    /// Puts a text in the field, instead of what is there.
    pub fn write(&self, text: String) {
        self.now().set_text(&text);
    }

    /// Has the agent write the draft better.
    pub fn enhance(&self) {
        self.now().enhance();
    }

    pub fn undo_enhance(&self) {
        self.now().undo_enhance();
    }

    /// Has the agent make the conversation shorter.
    pub fn compact(&self) {
        self.now().compact();
    }

    /// The microphone's button: starts to listen, or writes down what was said.
    pub fn dictate(&self) {
        self.now().dictate();
    }

    /// The system doesn't let the app listen, which it says.
    pub fn cant_listen(&self) {
        self.now().cant_listen();
    }

    /// Closes the microphone and forgets what it heard.
    pub fn stop_listening(&self) {
        self.now().dictation.stop_listening();
    }

    /// The user has read why a dictation didn't work.
    pub fn forget_why(&self) {
        self.now().dictation.forget_why();
    }

    /// The app is in front again: there may be other settings for dictation, and
    /// other models.
    pub fn look_at_voice(&self) {
        self.now().look_at_voice();
    }

    /// The menu of microphones opened.
    pub fn look_for_microphones(&self) {
        self.now().look_for_microphones();
    }

    /// Without one it is the system's own.
    pub fn pick_microphone(&self, id: Option<String>) {
        self.now().pick_microphone(id);
    }

    /// Adds the files at `paths`.
    pub fn attach(&self, paths: Vec<String>) {
        self.now().attach(paths);
    }

    /// Adds an image that was in the clipboard.
    pub fn attach_image(&self, media_type: String, bytes: Vec<u8>) {
        self.now().attach_image(media_type, bytes);
    }

    /// Adds an image that has a name.
    pub fn attach_picture(&self, name: String, media_type: String, bytes: Vec<u8>) {
        self.now().attach_named(name, media_type, bytes);
    }

    /// The user picked an element of a web page, and wrote `words` about it.
    /// Both wait for the user to send them.
    pub fn attach_element(&self, element: Element, words: &str) {
        self.now().add_element(element, words);
    }

    /// The image `file`, as a `data:` URL.
    pub fn picture(&self, file: u64) -> Option<String> {
        let now = self.now();
        let added = now.files.iter().find(|added| added.number == file)?;
        added.file()?.content.preview.clone()
    }

    pub fn remove_file(&self, file: u64) {
        self.now().files.retain(|added| added.number != file);
    }

    /// Puts the message that waits back into the field.
    pub fn edit_queued(&self) {
        self.now().edit_queued();
    }

    /// Takes the message that the chat's session couldn't be started with back
    /// into the field, and says why it couldn't.
    pub fn take_back(&self) {
        self.now().take_back();
    }

    /// Takes over what was written in `before`, which this composer takes the
    /// place of.
    pub fn take_over(&self, before: Arc<Composer>) {
        let unsent = before.now().leave();
        self.now().put_back(unsent);
    }

    pub fn drop_queued(&self) {
        self.now().queued = None;
    }

    /// The user picked an option of the question.
    pub fn pick_option(&self, option: String) {
        self.now().pick_option(&option);
    }

    /// The user wrote `words` as their own answer.
    pub fn write_answer(&self, words: String) {
        if let Some(answering) = &mut self.now().answering {
            answering.write(&words);
        }
    }

    /// Goes on with the answer that is there.
    pub fn next_question(&self) {
        self.now().next_question();
    }

    pub fn previous_question(&self) {
        self.now().previous_question();
    }

    pub fn skip_questions(&self) {
        self.now().skip_questions();
    }

    /// Lets the agent go on, once where that can't be done `always`. False when it
    /// doesn't ask.
    pub fn allow(&self, always: bool) -> bool {
        self.now().allow(always)
    }

    pub fn deny(&self) {
        self.now().deny();
    }

    /// The run panel opened: there may be agents and models since the app
    /// started.
    pub fn refresh_models(&self) {
        self.now().refresh_models();
    }

    pub fn set_model(&self, group: String, model: String) {
        self.now().set_model(&group, &model);
    }

    pub fn set_mode(&self, mode: String) {
        self.now().set_mode(&mode);
    }

    pub fn set_effort(&self, level: String) {
        self.now().set_effort(&level);
    }

    /// Changes the effort a step.
    pub fn turn_effort(&self, up: bool) {
        self.now().turn_effort(up);
    }
}

impl Now {
    fn session(&self) -> Option<&Session> {
        self.choices.session()
    }

    fn has_text(&self) -> bool {
        !self.text.trim().is_empty()
    }

    fn is_empty(&self) -> bool {
        !self.has_text() && self.files.is_empty()
    }

    /// Whether the agent waits for a yes or no: nothing else goes out then.
    fn is_locked(&self) -> bool {
        self.seen.permission.is_some()
    }

    fn server_name(&self, slug: &str) -> String {
        let server = self.servers.iter().find(|server| server.slug == slug);
        server.map_or(slug, |server| &server.server.name).to_owned()
    }

    fn look(&mut self) -> ComposerState {
        self.take_what_came();
        let now = self.links.chat.transcript().snapshot();
        let before = std::mem::replace(&mut self.seen, now);
        self.look_at_choices();
        self.look_at_map();
        self.look_at_chat(&before);
        self.look_at_dictation();
        self.forget();
        let (presence, says) = self.voice();
        let says = self.invites().unwrap_or(says);
        let context = self.context();
        let percent = context.percent();
        let limits = self.limits(context);
        let running = self.seen.turn.running;
        let is_written = std::mem::take(&mut self.is_written);
        let does = self.does();
        ComposerState {
            written: is_written.then(|| ComposerText {
                text: self.text.clone(),
                caret: units::of(&self.text, self.caret),
            }),
            effects: std::mem::take(&mut self.effects),
            presence,
            elsewhere: self.session().and_then(open_elsewhere),
            says,
            does,
            is_running: running,
            is_locked: self.is_locked(),
            marks: marked(&self.text, &self.known_names())
                .into_iter()
                .map(|at| units::range(&self.text, at))
                .collect(),
            files: self.files.iter().map(Added::shown).collect(),
            queued: self.queued.as_ref().map(Unsent::shown),
            question: self.question(),
            permission: self.asking.as_ref().map(Asking::shown),
            picking: self.picking.as_ref().and_then(Picking::shown),
            enhanced: self.enhanced.shown(),
            can_enhance: self.can_enhance(),
            dictation: self.dictation(does),
            limits,
            can_compact: percent >= COMPACTS_FROM
                && !running
                && self.answering.is_none()
                && !self.is_locked(),
            place: self.place(),
            choices_number: self.choices_number,
            on_map: self.on_map(),
            servers: self.shown_servers(),
        }
    }

    fn take_what_came(&mut self) {
        while let Ok(what) = self.came.try_recv() {
            match what {
                Came::Files(files) => self.add_files(files),
                Came::Found { typed, files } => self.take_found(&typed, files),
                Came::Plugins(plugins) => self.plugins = plugins,
                Came::Enhanced { draft, written } => self.take_enhanced(draft, written),
                Came::Prompts { name, read } => self.send_named(&name, read),
                Came::Microphones(listed) => self.take_microphones(listed),
                Came::Attached(kept) => self.attached(kept),
            }
        }
    }

    /// Takes what changed in the chat.
    fn look_at_chat(&mut self, before: &Transcript) {
        let (ran, runs) = (before.turn.running, self.seen.turn.running);
        if runs && !ran {
            self.began = Some(Instant::now());
            self.done_in = None;
        }
        if !runs {
            if let Some(began) = self.began.take() {
                let took = i64::try_from(began.elapsed().as_millis()).ok();
                self.done_in = took.map(|took| (took, Instant::now() + SAYS_DONE));
                self.door.knock_after(SAYS_DONE, &self.links.runtime);
            }
        }
        self.look_at_questions();
        self.look_at_permission();
        // It stays there until the core has carried out `draft_taken`.
        let refused = self.seen.draft.clone();
        let is_new = !same(before.draft.as_ref(), refused.as_ref());
        if let Some(draft) = refused.filter(|_| is_new) {
            self.put_back(Unsent::refused(&draft));
            self.links.chat.draft_taken();
        }
        if !runs {
            self.send_queued();
        }
    }

    /// Lets go of what has said long enough what it says.
    fn forget(&mut self) {
        let now = Instant::now();
        if self.done_in.is_some_and(|(_, until)| until <= now) {
            self.done_in = None;
        }
        self.enhanced.forget(now);
        self.dictation.forget(now);
    }

    /// Does something with the names of the servers and sessions.
    pub(super) fn with_names<Made>(&self, make: impl FnOnce(Names<'_>) -> Made) -> Made {
        let sessions = &self.sessions.0;
        let agent = |id: &str| {
            let session = sessions.iter().find(|session| session.id == id);
            session.map(|session| session.title.clone())
        };
        make(Names {
            server: &|slug| self.server_name(slug),
            agent: &agent,
        })
    }

    /// The words for what the agent is at.
    fn voice(&self) -> (Presence, String) {
        let folder = self.session();
        let folder = folder.map(|session| folder_name(&session.project_path));
        let typing = Typing {
            has_text: self.has_text(),
            folder: folder.filter(|folder| !folder.is_empty()),
            done_in: self.done_in.map(|(took, _)| took),
            is_draft: self.is_draft(),
            is_fleet: self.links.map.is_some(),
        };
        self.with_names(|names| voice(&self.seen, typing, names))
    }

    fn does(&self) -> Does {
        let answering = self.answering.as_ref();
        let is_locked = self.is_locked();
        // What is for an agent doesn't wait for Fleet.
        let waits = is_locked || answering.is_some() || !self.has_target();
        Does::at(Moment {
            runs: self.seen.turn.running && waits,
            is_locked,
            is_empty: self.is_empty(),
            answered: answering.map(|answering| answering.is_answered(&self.text)),
        })
    }
}

/// From how full a context on it offers to compact the chat.
const COMPACTS_FROM: u64 = 20;

/// Whether these are the same one.
fn same<T>(one: Option<&Arc<T>>, other: Option<&Arc<T>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (one, other) => one.is_none() && other.is_none(),
    }
}

/// Tells one window when to look at a composer again.
#[derive(uniffi::Object)]
pub struct ComposerUpdates {
    chat: Updates<Transcript>,
    sessions: Updates<Sessions>,
    lineup: Updates<Lineup>,
    others: Mutex<Others>,
    looks_at_branches: JoinHandle<()>,
    looks_at_models: JoinHandle<()>,
    looks_at_servers: JoinHandle<()>,
    looks_at_limits: JoinHandle<()>,
}

#[uniffi::export]
impl ComposerUpdates {
    /// Returns when there may be something new to look at: true, or false once
    /// the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let (mut servers, mut changed) = self.others().clone();
        let goes_on = {
            let (mut servers, mut changed) = (pin!(servers.changed()), pin!(changed.changed()));
            // Once they are told, nobody is left to tell more.
            let mut is_told = false;
            poll_fn(|cx| {
                let mut has_changed = false;
                if !is_told {
                    if let Poll::Ready(told) = servers.as_mut().poll(cx) {
                        is_told = true;
                        has_changed = told.is_ok();
                    }
                }
                let polled = [
                    self.chat.drain(cx),
                    self.sessions.drain(cx),
                    self.lineup.drain(cx),
                ];
                if polled.contains(&None) {
                    return Poll::Ready(false);
                }
                has_changed |= polled.contains(&Some(true));
                match (has_changed, changed.as_mut().poll(cx)) {
                    (_, Poll::Ready(told)) => Poll::Ready(told.is_ok()),
                    (true, Poll::Pending) => Poll::Ready(true),
                    (false, Poll::Pending) => Poll::Pending,
                }
            })
            .await
        };
        // Whoever looks now sees all of it.
        let mut others = self.others();
        others.0.mark_unchanged();
        others.1.mark_unchanged();
        goes_on
    }

    /// Unsubscribes, and ends the wait of whoever waits.
    pub fn close(&self) {
        self.looks_at_branches.abort();
        self.looks_at_models.abort();
        self.looks_at_servers.abort();
        self.looks_at_limits.abort();
        self.chat.close();
        self.sessions.close();
        self.lineup.close();
    }
}

type Others = (watch::Receiver<Vec<Attachment>>, watch::Receiver<()>);

impl ComposerUpdates {
    fn others(&self) -> MutexGuard<'_, Others> {
        self.others.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for ComposerUpdates {
    fn drop(&mut self) {
        self.looks_at_branches.abort();
        self.looks_at_models.abort();
        self.looks_at_servers.abort();
        self.looks_at_limits.abort();
    }
}
