//! Runs the user's routines when they are due, and keeps what became of them
//! (`services/routines-runtime.ts`). They run while the app is open.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_client::protocol::{NewSession, Session, SessionChange};
use fleetify_client::{Client, ClientError};
use fleetify_desktop::system::local_offset;
use fleetify_viewmodel::chat::composer::enhanced_text;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm, EnhanceError, Outgoing, Transcript};
use fleetify_viewmodel::observe::Subscription;
use fleetify_viewmodel::routines::activity::{failure, outcome};
use fleetify_viewmodel::routines::form::sessions_of_user;
use fleetify_viewmodel::routines::{next_run, Book, Routine, Run, Schedule, Status, Target};
use fleetify_viewmodel::sessions::SessionListVm;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{interval, timeout, Instant, MissedTickBehavior};

use crate::backend_ready::{wait_until_bound, BackendStart};
use crate::session_removal::is_terminal_linked;
use crate::ui_state::UiStateStore;
use crate::ViewModels;

/// How often it is looked which routines are due.
const LOOK_EVERY: Duration = Duration::from_secs(30);
/// How long a turn may take to begin.
const BEGIN_LIMIT: Duration = Duration::from_secs(30);
/// How long the last words of a turn may take.
const QUIET: Duration = Duration::from_secs(1);
/// How long a session has to be free after another turn. What the user has
/// waiting there goes out sooner, and what came of that turn isn't taken for the
/// run's.
const BREATH: Duration = Duration::from_secs(2);
/// How long the app may not hear from a session at a time.
const LINK_LIMIT: Duration = Duration::from_secs(120);

const SESSION_GONE: &str = "Routine targets a session that no longer exists";
const NO_FOLDER: &str = "New-session routines need a project folder";
const NOT_LINKED: &str = "Lost the connection to the session";
const NOT_BEGUN: &str = "The agent didn't start";
const STOPPED: &str = "Stopped by user";

/// Cheap to clone.
#[derive(Clone)]
pub struct Routines {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    sessions: SessionListVm,
    chats: ChatsVm,
    remembered: UiStateStore,
    runtime: Handle,
    book: watch::Sender<Arc<Book>>,
    work: Mutex<JoinSet<()>>,
}

/// The routines run while this is there. Without it they stop where they are,
/// and what ran counts as interrupted from the next [`Routines`] on.
#[must_use]
pub struct Running(Routines);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.work().abort_all();
    }
}

impl Routines {
    /// The routines as they were `remembered`. From [`start`](Self::start) on
    /// they run by themselves.
    pub fn new(
        client: Client,
        models: &ViewModels,
        remembered: UiStateStore,
        runtime: Handle,
    ) -> Self {
        let book = remembered.get().routines;
        let this = Self {
            kept: Arc::new(Kept {
                client,
                sessions: models.sessions.clone(),
                chats: models.chats.clone(),
                remembered,
                runtime,
                book: watch::Sender::new(book.clone()),
                work: Mutex::default(),
            }),
        };
        this.hide_sessions(&book);
        this.change(Book::end_interrupted);
        this
    }

    /// Runs what is due from now on, once the backend is up.
    pub fn start(&self, started: watch::Receiver<BackendStart>) -> Running {
        let this = self.clone();
        self.spawn(async move {
            wait_until_bound(started).await;
            // Until then a routine's own session would seem to be gone.
            this.sessions_listed().await;
            let mut looks = interval(LOOK_EVERY);
            looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                looks.tick().await;
                this.run_due();
            }
        });
        Running(self.clone())
    }

    fn work(&self) -> MutexGuard<'_, JoinSet<()>> {
        // What a panic left behind is still a whole value.
        let work = self.kept.work.lock();
        work.unwrap_or_else(PoisonError::into_inner)
    }

    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut all = self.work();
        // Lets go of what has ended.
        while all.try_join_next().is_some() {}
        all.spawn_on(work, &self.kept.runtime);
    }

    pub fn known(&self) -> Arc<Book> {
        self.kept.book.borrow().clone()
    }

    /// The same, to follow.
    pub fn book(&self) -> watch::Receiver<Arc<Book>> {
        self.kept.book.subscribe()
    }

    /// Saves a routine: a new one, which has no ID yet, or what the user changed
    /// of one. A new one with a schedule runs at once.
    pub fn save(&self, mut routine: Routine) {
        let is_new = routine.id.is_empty();
        if is_new {
            routine.id = new_id();
            routine.created_at = now();
        }
        let id = routine.id.clone();
        let runs = is_new && routine.schedule != Schedule::Manual;
        self.change(|book| book.save(routine));
        if runs {
            self.run(&id);
        }
    }

    /// Takes out a routine with its runs, and stops the one that goes on.
    pub fn delete(&self, routine_id: &str) {
        self.change(|book| book.delete(routine_id));
    }

    /// Has a routine run by itself, or no longer.
    pub fn set_enabled(&self, routine_id: &str, is_enabled: bool) {
        self.change(|book| {
            if let Some(routine) = book.routine_mut(routine_id) {
                routine.is_enabled = is_enabled;
            }
        });
    }

    /// Has an agent write instructions better, in Fleet's own session or else in
    /// one of the user's.
    ///
    /// # Errors
    ///
    /// With what to say where nothing better came of it.
    pub async fn enhance(&self, text: &str) -> Result<String, &'static str> {
        let Some(session) = self.writer() else {
            return Err("No session available for AI rewrite");
        };
        // It has to be open for as long.
        let chat = self.kept.chats.open(&session);
        match chat.enhance(text).await {
            Ok(better) => match enhanced_text(&better, text) {
                Some(better) => Ok(better.to_owned()),
                None => Err("Looks good as is"),
            },
            Err(EnhanceError::TimedOut) => Err("Enhance timed out"),
            Err(_) => Err("Enhance unavailable, try again"),
        }
    }

    /// The session whose agent writes instructions better.
    fn writer(&self) -> Option<String> {
        let sessions = &self.kept.sessions;
        let fleet = sessions.list().snapshot().fleet;
        let all = sessions.sessions().snapshot();
        let theirs = sessions_of_user(&all.0, fleet.as_deref());
        let mut theirs = theirs.iter().filter(|session| !is_terminal_linked(session));
        let fleet = fleet.as_deref().map(str::to_owned);
        fleet.or_else(|| theirs.next().map(|session| session.id.clone()))
    }

    /// Runs a routine now, unless it does already.
    pub fn run(&self, routine_id: &str) {
        let run = Run {
            id: new_id(),
            routine_id: routine_id.to_owned(),
            started_at: now(),
            finished_at: None,
            status: Status::Running,
            session_id: None,
            needs_user: false,
            error: None,
            outcome: None,
        };
        let mut begins = false;
        self.change(|book| {
            begins = book.routine(routine_id).is_some() && book.live_run(routine_id).is_none();
            if begins {
                book.begin(run.clone());
            }
        });
        if begins {
            let this = self.clone();
            self.spawn(async move {
                this.carry_out(&run).await;
            });
        }
    }

    pub fn stop_run(&self, run_id: &str) {
        self.change(|book| book.end(run_id, now(), Err(STOPPED.to_owned()), None));
    }

    /// Takes out a run, and stops it if it goes on.
    pub fn delete_run(&self, run_id: &str) {
        self.change(|book| book.delete_run(run_id));
    }

    fn run_due(&self) {
        let (book, now) = (self.known(), now());
        for routine in book.routines.iter().filter(|routine| routine.is_enabled) {
            if next_run(routine, local_offset).is_some_and(|at| at <= now) {
                self.run(&routine.id);
            }
        }
    }

    /// Does what the run `run` is for. It is over as soon as the book says so:
    /// the user stopped it, or deleted it.
    async fn carry_out(&self, run: &Run) {
        let Some(routine) = self.known().routine(&run.routine_id).cloned() else {
            return;
        };
        let session = match self.session_for(&routine).await {
            Ok(session) => session,
            Err(why) => return self.end(run, Err(why), None),
        };
        self.change(|book| book.set_session(&run.id, &session));
        let chat = self.kept.chats.open(&session);
        // Until the message is sent, a turn there is the user's: a stop leaves
        // it alone.
        let ready = self.make_ready(&chat, run, &routine);
        let routine = match self.unless_stopped(&chat, run, ready).await {
            Some(Ok(routine)) => routine,
            Some(Err(why)) => return self.end(run, Err(why), None),
            None => return,
        };
        if routine.instructions.trim().is_empty() {
            return self.end(run, Ok(()), None);
        }
        let since = now();
        chat.send(Outgoing {
            text: routine.prompt(),
            quiet: true,
            ..Outgoing::default()
        });
        self.set_last_sent(&routine, Some(routine.instructions.clone()));
        let over = self
            .unless_stopped(&chat, run, turn_over(&chat, since))
            .await;
        if over.is_none() {
            chat.stop();
        }
        let messages = chat.transcript().snapshot().messages;
        let last = outcome(&messages, since);
        let Some(over) = over else {
            self.change(|book| book.set_outcome(&run.id, last));
            return;
        };
        let failed = over.err().or_else(|| failure(&messages, since));
        if failed.is_some() {
            // It is told again what changed.
            self.set_last_sent(&routine, routine.last_sent.clone());
        }
        self.end(run, failed.map_or(Ok(()), Err), last);
    }

    /// Waits for `work`, unless the run ends before: `None`. Meanwhile the book
    /// says whether the session's agent waits for the user.
    async fn unless_stopped<T>(
        &self,
        chat: &ChatTranscriptVm,
        run: &Run,
        work: impl Future<Output = T>,
    ) -> Option<T> {
        let mut book = self.book();
        tokio::select! {
            biased;
            _ = book.wait_for(|book| !book.is_running(&run.id)) => None,
            () = self.tell_needs(chat, run) => None,
            done = work => Some(done),
        }
    }

    /// Notes in the book whether the session's agent waits for the user, for as
    /// long as it is asked to.
    async fn tell_needs(&self, chat: &ChatTranscriptVm, run: &Run) {
        let mut updates = chat.transcript().subscribe();
        let mut told = None;
        while updates.next().await.is_some() {
            let shown = chat.transcript().snapshot();
            let needs_user = shown.permission.is_some() || shown.questions.is_some();
            if told.replace(needs_user) != Some(needs_user) {
                self.change(|book| book.set_needs_user(&run.id, needs_user));
            }
        }
        std::future::pending().await
    }

    /// Waits until `chat`'s session is free, and sets it up as `begun`, the
    /// routine of `run`, says. Returns the routine as it is by then.
    async fn make_ready(
        &self,
        chat: &ChatTranscriptVm,
        run: &Run,
        begun: &Arc<Routine>,
    ) -> Result<Arc<Routine>, String> {
        if free(chat).await? {
            self.change(|book| book.got_its_turn(&run.id, now()));
        }
        let book = self.known();
        let edited = book.routine(&begun.id);
        // One that needs another session by now has it from its next run on.
        let routine = edited.filter(|routine| routine.shares_session(begun));
        let routine = routine.unwrap_or(begun).clone();
        if routine.target == Target::New {
            if let Some(change) = self.set_up(&routine, chat.session_id()) {
                let done = chat.set_up(change).await;
                done.map_err(|error| error.to_string())?;
            }
        }
        Ok(routine)
    }

    /// What of the session differs from what `routine` says.
    fn set_up(&self, routine: &Routine, session_id: &str) -> Option<SessionChange> {
        let sessions = self.kept.sessions.sessions().snapshot();
        let session = sessions.0.iter().find(|session| session.id == session_id)?;
        let other = |new: &str, now: &str| (!new.is_empty() && new != now).then(|| new.to_owned());
        let model = session.model_name.as_deref().unwrap_or_default();
        let effort = session.effort.as_deref().unwrap_or_default();
        let change = SessionChange {
            model_name: other(&routine.model_id, model),
            effort: other(routine.effort.as_deref().unwrap_or_default(), effort),
            permission_mode: other(&routine.permission_mode, &session.permission_mode),
            ..SessionChange::default()
        };
        (change != SessionChange::default()).then_some(change)
    }

    /// The session that `routine` works in: the user's, its own, or a new one.
    async fn session_for(&self, routine: &Routine) -> Result<String, String> {
        self.sessions_listed().await;
        let sessions = self.kept.sessions.sessions().snapshot();
        let is_there = |id: &&String| sessions.0.iter().any(|session| session.id == **id);
        if routine.target == Target::Resume {
            let session = routine.resume_session_id.as_ref().filter(is_there);
            return session.cloned().ok_or_else(|| SESSION_GONE.to_owned());
        }
        if let Some(own) = routine.rolling_session_id.as_ref().filter(is_there) {
            return Ok(own.clone());
        }
        if routine.project_path.trim().is_empty() {
            return Err(NO_FOLDER.to_owned());
        }
        let name = Some(&routine.name).filter(|name| !name.is_empty());
        let session = NewSession {
            title: name.map_or("Routine", String::as_str).to_owned(),
            project_path: routine.project_path.clone(),
            tool: routine.provider.clone(),
            model_name: Some(routine.model_id.clone()).filter(|id| !id.is_empty()),
            use_worktree: routine.use_worktree,
            permission_mode: Some(routine.permission_mode.clone()),
            effort: routine.effort.clone(),
            agent_template: routine.agent_template.clone(),
            ..NewSession::default()
        };
        let made = self.kept.client.create_session(&session).await;
        let made = made.map_err(|error| said(&error))?;
        Ok(self.take_in(routine, made))
    }

    /// Has the later runs of `routine` go on with the session made for it.
    fn take_in(&self, routine: &Routine, made: Session) -> String {
        let id = made.id.clone();
        self.change(|book| {
            // Deleted meanwhile: the session is the user's.
            let Some(kept) = book.routine_mut(&routine.id) else {
                return;
            };
            if kept.shares_session(routine) {
                kept.rolling_session_id = Some(id.clone());
                // It was told nothing yet.
                kept.last_sent = None;
            }
            book.sessions.insert(id.clone(), routine.id.clone());
        });
        // The list knows by now to leave it out.
        self.kept.sessions.add(made);
        id
    }

    /// Waits until the backend has listed the sessions once.
    async fn sessions_listed(&self) {
        let list = self.kept.sessions.list();
        let mut updates = list.subscribe();
        while !list.snapshot().loaded {
            if updates.next().await.is_none() {
                return;
            }
        }
    }

    fn end(&self, run: &Run, ended: Result<(), String>, last: Option<Last>) {
        if let Err(why) = &ended {
            tracing::warn!(why, "a routine's run failed");
        }
        self.change(|book| book.end(&run.id, now(), ended, last));
    }

    /// Notes what the session that `routine` works in was told last, unless the
    /// user has it work in another one by now.
    fn set_last_sent(&self, routine: &Routine, sent: Option<String>) {
        self.change(|book| {
            let kept = book.routine_mut(&routine.id);
            if let Some(kept) = kept.filter(|kept| kept.shares_session(routine)) {
                kept.last_sent = sent;
            }
        });
    }

    fn change(&self, change: impl FnOnce(&mut Book)) {
        self.kept.book.send_if_modified(|kept| {
            let mut book = (**kept).clone();
            change(&mut book);
            if book == **kept {
                return false;
            }
            let hides_others = book.hidden() != kept.hidden();
            *kept = Arc::new(book);
            if hides_others {
                self.hide_sessions(kept);
            }
            self.kept
                .remembered
                .update(|state| state.routines = kept.clone());
            true
        });
    }

    /// Has the session list leave out the sessions that the routines made.
    fn hide_sessions(&self, book: &Book) {
        self.kept.sessions.set_hidden(book.hidden());
    }
}

type Last = fleetify_viewmodel::routines::Outcome;

/// Waits until no turn runs in `chat`'s session. Returns whether one did.
async fn free(chat: &ChatTranscriptVm) -> Result<bool, String> {
    let mut updates = chat.transcript().subscribe();
    let mut was_busy = false;
    loop {
        let shown = chat.transcript().snapshot();
        let limit = if !shown.linked {
            Some(LINK_LIMIT)
        } else if shown.turn.running {
            was_busy = true;
            None
        } else if was_busy {
            Some(BREATH)
        } else {
            return Ok(false);
        };
        match changed(&mut updates, limit).await {
            Change::Came => {}
            Change::Late if shown.linked => return Ok(true),
            Change::Late | Change::Closed => return Err(NOT_LINKED.to_owned()),
        }
    }
}

/// Waits until the turn of what was sent at `since` is over, or can't be: the
/// chat says why. What it shows while it isn't linked says nothing about the
/// turn.
async fn turn_over(chat: &ChatTranscriptVm, since: i64) -> Result<(), String> {
    let mut updates = chat.transcript().subscribe();
    let mut has_run = false;
    // The turn is over, but its last words may still come.
    let mut settled = None;
    let begins = Instant::now() + BEGIN_LIMIT;
    loop {
        let shown = chat.transcript().snapshot();
        let limit = if !shown.linked {
            settled = None;
            Some(LINK_LIMIT)
        } else if shown.turn.running {
            if settled.is_some() {
                // The next one is the user's.
                return Ok(());
            }
            has_run = true;
            None
        } else if has_run {
            let until = *settled.get_or_insert_with(|| Instant::now() + QUIET);
            Some(until.saturating_duration_since(Instant::now()))
        } else if failure(&shown.messages, since).is_some() {
            return Ok(());
        } else {
            Some(begins.saturating_duration_since(Instant::now()))
        };
        match changed(&mut updates, limit).await {
            Change::Came => {}
            Change::Late if !shown.linked => return Err(NOT_LINKED.to_owned()),
            Change::Late if !has_run => return Err(NOT_BEGUN.to_owned()),
            Change::Late | Change::Closed => return Ok(()),
        }
    }
}

enum Change {
    Came,
    /// None did for as long as it was waited.
    Late,
    /// None will: the app is closing.
    Closed,
}

/// Waits for the chat to change, for `limit` at the most if there is one.
async fn changed(updates: &mut Subscription<Transcript>, limit: Option<Duration>) -> Change {
    let next = match limit {
        Some(limit) => timeout(limit, updates.next()).await,
        None => Ok(updates.next().await),
    };
    match next {
        Ok(Some(_)) => Change::Came,
        Ok(None) => Change::Closed,
        Err(_) => Change::Late,
    }
}

fn said(error: &ClientError) -> String {
    match error {
        ClientError::Refused { message, .. } if !message.is_empty() => message.clone(),
        error => error.to_string(),
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Now, in Unix milliseconds.
fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    i64::try_from(now.unwrap_or_default().as_millis()).unwrap_or(i64::MAX)
}
