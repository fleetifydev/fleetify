//! The session list as it lives: what the backend says of the sessions, what
//! the user does with them, and the list that comes of it.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{now_ms, Session, SessionChange, StatusChange};
use fleetify_client::{status, Client, ClientError};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval, sleep_until, Instant, MissedTickBehavior};

use super::list::{ChatGlance, Entry, GroupBy, ListOptions, Listing, Mode, SortBy};
use super::order::{can_drop, plan_drop, Drop, Place};
use crate::collation::Collation;
use crate::fleet::turn::FLEET_TITLE;
use crate::observe::{list, ListChange, Observable, Pace, Publisher, Snapshot};
use crate::work::{Asks, Calls, Closed, Step};

/// How often the backend is asked for the list while a window shows it.
const REFRESH: Duration = Duration::from_secs(5);

/// The session list at a moment.
#[derive(Debug, Clone, Default)]
pub struct SessionList {
    /// Its lines, top to bottom.
    pub entries: Arc<Vec<Arc<Entry>>>,
    /// The sessions in the list's order, for what a drag may do.
    pub places: Arc<Vec<Place>>,
    pub options: Arc<ListOptions>,
    /// The session behind Fleet's own chat, which is no row of the list.
    pub fleet: Option<Arc<str>>,
    /// Whether the backend has answered yet. Until then the list is not
    /// empty but unknown.
    pub loaded: bool,
    /// Why the backend's last answer isn't here. The list is the one before.
    pub trouble: Option<Arc<str>>,
}

/// One thing that changed in the list.
#[derive(Debug, Clone)]
pub enum SessionListChange {
    Entries(ListChange<Arc<Entry>>),
    Places(Arc<Vec<Place>>),
    Options(Arc<ListOptions>),
    Fleet(Option<Arc<str>>),
    Loaded,
    Trouble(Option<Arc<str>>),
}

impl Snapshot for SessionList {
    type Change = SessionListChange;

    fn changes_to(&self, next: &Self) -> Vec<SessionListChange> {
        let mut changes: Vec<_> = list::changes(&self.entries, &next.entries, Entry::key)
            .into_iter()
            .map(SessionListChange::Entries)
            .collect();
        if self.places != next.places {
            changes.push(SessionListChange::Places(next.places.clone()));
        }
        if self.options != next.options {
            changes.push(SessionListChange::Options(next.options.clone()));
        }
        if self.fleet != next.fleet {
            changes.push(SessionListChange::Fleet(next.fleet.clone()));
        }
        if self.loaded != next.loaded {
            changes.push(SessionListChange::Loaded);
        }
        if self.trouble != next.trouble {
            changes.push(SessionListChange::Trouble(next.trouble.clone()));
        }
        changes
    }

    fn apply(&mut self, change: SessionListChange) {
        match change {
            SessionListChange::Entries(change) => change.apply(Arc::make_mut(&mut self.entries)),
            SessionListChange::Places(places) => self.places = places,
            SessionListChange::Options(options) => self.options = options,
            SessionListChange::Fleet(fleet) => self.fleet = fleet,
            SessionListChange::Loaded => self.loaded = true,
            SessionListChange::Trouble(trouble) => self.trouble = trouble,
        }
    }
}

impl SessionList {
    /// Whether dropping `dragged`'s row on `target`'s does anything.
    pub fn can_drop(&self, dragged: &str, target: &str) -> bool {
        can_drop(&self.places, dragged, target)
    }
}

/// The sessions themselves, in the backend's order.
#[derive(Debug, Clone, Default)]
pub struct Sessions(pub Arc<Vec<Arc<Session>>>);

impl Snapshot for Sessions {
    type Change = ListChange<Arc<Session>>;

    fn changes_to(&self, next: &Self) -> Vec<Self::Change> {
        list::changes(&self.0, &next.0, |session| session.id.clone())
    }

    fn apply(&mut self, change: Self::Change) {
        change.apply(Arc::make_mut(&mut self.0));
    }
}

/// Why a command wasn't carried out.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error(transparent)]
    Backend(#[from] ClientError),
    #[error("there is no such session")]
    NoSession,
    /// Some sessions kept their old place.
    #[error("{failed} of {all} sessions couldn't be moved")]
    PartlyMoved { failed: usize, all: usize },
    #[error(transparent)]
    Closed(#[from] Closed),
}

type Outcome<T = ()> = Result<T, CommandError>;

/// What the user does with the session list. Cheap to clone; the view model
/// ends once every clone is dropped.
///
/// A command is given when it is called, not when it is awaited, and goes on
/// if its future is dropped.
#[derive(Clone)]
pub struct SessionListVm {
    asks: Asks<Core>,
    list: Observable<SessionList>,
    sessions: Observable<Sessions>,
}

impl SessionListVm {
    /// The view model over `client`, its names sorted for `locale` (`tr-TR`),
    /// set up as `options` say. The caller spawns the task on a tokio runtime.
    pub fn new(
        client: Client,
        locale: &str,
        options: ListOptions,
    ) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let (statuses, listen) = status::changes(client.transport());
        let (asks, asked) = Asks::new();
        let first = SessionList {
            options: Arc::new(options.clone()),
            ..SessionList::default()
        };
        let list = Publisher::new(first);
        let known = Publisher::new(Sessions::default());
        let vm = Self {
            asks,
            list: list.observable(),
            sessions: known.observable(),
        };
        let core = Core {
            client,
            collation: Collation::new(locale),
            options,
            sessions: Vec::new(),
            chats: HashMap::new(),
            removed: HashSet::new(),
            fleet: None,
            loaded: false,
            trouble: None,
            shown: true,
            asking: false,
            moving: 0,
            changes: 0,
            changed: false,
            calls: Calls::new(),
            list,
            known,
        };
        let task = async move {
            tokio::select! {
                () = core.run(asked, statuses) => {}
                () = listen => {}
            }
        };
        (vm, task)
    }

    /// The list, to watch.
    pub fn list(&self) -> &Observable<SessionList> {
        &self.list
    }

    /// Every session there is, those the list leaves out included.
    pub fn sessions(&self) -> &Observable<Sessions> {
        &self.sessions
    }

    /// Whether a window shows the list. While none does, the backend isn't
    /// asked for it.
    pub fn set_shown(&self, shown: bool) {
        self.asks.tell(move |core| {
            if shown && !core.shown {
                core.refresh();
            }
            core.shown = shown;
        });
    }

    /// Asks the backend for the list now.
    pub fn refresh(&self) {
        self.asks.tell(Core::refresh);
    }

    /// Shows what a session does before the backend says it.
    pub fn set_status(&self, session_id: &str, status: &str) {
        let (id, status) = (session_id.to_owned(), status.to_owned());
        self.asks
            .tell(move |core| core.change(&id, |session| session.status = status));
    }

    /// What the list shows of a session's chat, or that it is gone.
    pub fn set_chat(&self, session_id: &str, glance: Option<ChatGlance>) {
        let id = session_id.to_owned();
        self.asks.tell(move |core| {
            match glance {
                Some(glance) if core.chats.get(&id) == Some(&glance) => return,
                Some(glance) => core.chats.insert(id, glance),
                None => core.chats.remove(&id),
            };
            core.changed = true;
        });
    }

    fn set(&self, set: impl FnOnce(&mut ListOptions) + Send + 'static) {
        self.asks.tell(|core| {
            set(&mut core.options);
            core.changed = true;
        });
    }

    pub fn set_mode(&self, mode: Mode) {
        self.set(move |options| options.mode = mode);
    }

    /// Shows only the sessions with `text` in their name. Empty shows all.
    pub fn search(&self, text: &str) {
        let text = text.to_owned();
        self.set(move |options| options.search = text);
    }

    pub fn sort_by(&self, sort_by: SortBy) {
        self.set(move |options| options.sort_by = sort_by);
    }

    pub fn group_by(&self, group_by: GroupBy) {
        self.set(move |options| options.group_by = group_by);
    }

    /// Folds a heading's rows away, or shows them.
    pub fn fold_group(&self, name: &str, folded: bool) {
        let name = name.to_owned();
        self.set(move |options| put(&mut options.folded_groups, name, folded));
    }

    /// Folds away the rows of every heading there is, or shows them all.
    pub fn fold_all_groups(&self, folded: bool) {
        self.asks.tell(move |core| {
            core.options.folded_groups.clear();
            if folded {
                let names = core
                    .entries()
                    .1
                    .into_iter()
                    .filter_map(|entry| match &*entry {
                        Entry::Group(group) => Some(group.name.clone()),
                        _ => None,
                    });
                core.options.folded_groups = names.collect();
            }
            core.changed = true;
        });
    }

    /// Folds away the rows nested under a session, or shows them.
    pub fn fold_nest(&self, session_id: &str, folded: bool) {
        let id = session_id.to_owned();
        self.set(move |options| put(&mut options.folded_nests, id, folded));
    }

    /// The sessions that are open, one in each pane.
    pub fn set_open(&self, session_ids: Vec<String>) {
        self.set(move |options| options.open = session_ids);
    }

    /// The sessions a routine started, which the list leaves out.
    pub fn set_hidden(&self, session_ids: HashSet<String>) {
        self.set(move |options| options.hidden = session_ids);
    }

    /// A session just made is listed before the backend is asked again.
    pub fn add(&self, session: Session) {
        self.asks.tell(|core| core.add(session));
    }

    /// Takes a session over as the backend has it since it was changed.
    pub fn replace(&self, session: Session) {
        self.asks.tell(|core| {
            let id = session.id.clone();
            core.change(&id, |had| *had = session);
        });
    }

    /// Pins a session, or lets it go.
    pub fn pin(&self, session_id: &str, pinned: bool) -> impl Future<Output = Outcome> + Send {
        let id = session_id.to_owned();
        self.command(move |core, answer| core.pin(id, pinned, answer))
    }

    /// Carries out dropping `dragged`'s row on `target`'s.
    pub fn drop_on(&self, dragged: &str, target: &str) -> impl Future<Output = Outcome> + Send {
        let (dragged, target) = (dragged.to_owned(), target.to_owned());
        self.command(move |core, answer| core.drop_on(dragged, &target, answer))
    }

    /// Gives a session another title.
    pub fn rename(&self, session_id: &str, title: &str) -> impl Future<Output = Outcome> + Send {
        let (id, title) = (session_id.to_owned(), title.to_owned());
        self.command(move |core, answer| core.rename(id, title, answer))
    }

    /// Changes how a session's agent runs, from its next message on: the
    /// agent, its model, the effort and what it may do unasked. It shows at
    /// once, and is taken back if the backend refuses it.
    pub fn set_up(
        &self,
        session_id: &str,
        change: SessionChange,
    ) -> impl Future<Output = Outcome> + Send {
        let id = session_id.to_owned();
        self.command(move |core, answer| core.set_up(id, change, answer))
    }

    /// Lets a session spend up to `limit` dollars, or as much as it takes.
    pub fn set_budget(
        &self,
        session_id: &str,
        limit: Option<f64>,
    ) -> impl Future<Output = Outcome> + Send {
        let id = session_id.to_owned();
        self.command(move |core, answer| {
            let client = core.client.clone();
            let call = async move { (client.set_budget(&id, limit).await, id) };
            core.calls.start(call, move |core, (done, id)| {
                if done.is_ok() {
                    core.change(&id, |session| session.budget_limit = limit);
                }
                let _ = answer.send(done.map_err(Into::into));
            });
        })
    }

    /// Takes a session off the list. The backend keeps it.
    pub fn archive(&self, session_id: &str) -> impl Future<Output = Outcome> + Send {
        self.take_off(session_id, |client, id| async move {
            client.archive_session(&id).await
        })
    }

    /// Removes a session for good, with its messages and the worktree the app
    /// made for it. The app asks the user first, and keeps what is uncommitted
    /// there.
    pub fn delete(&self, session_id: &str) -> impl Future<Output = Outcome> + Send {
        self.take_off(session_id, |client, id| async move {
            client.delete_session(&id).await
        })
    }

    fn take_off<F>(
        &self,
        session_id: &str,
        call: impl FnOnce(Client, String) -> F + Send + 'static,
    ) -> impl Future<Output = Outcome> + Send
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        let id = session_id.to_owned();
        self.command(move |core, answer| {
            core.remove(&id);
            let call = call(core.client.clone(), id.clone());
            let call = async move { (call.await, id) };
            core.calls.start(call, |core, (done, id)| {
                if done.is_err() {
                    // Still there: the next answer lists it again.
                    core.removed.remove(&id);
                }
                let _ = answer.send(done.map_err(Into::into));
            });
        })
    }

    /// A copy of a session, listed.
    pub fn fork(&self, session_id: &str) -> impl Future<Output = Outcome<Session>> + Send {
        let id = session_id.to_owned();
        self.command(move |core, answer| {
            let client = core.client.clone();
            let call = async move { client.fork_session(&id).await };
            core.calls.start(call, |core, forked| {
                if let Ok(session) = &forked {
                    core.add(session.clone());
                }
                let _ = answer.send(forked.map_err(Into::into));
            });
        })
    }

    /// Ends a session's turn and its agent's process.
    pub fn stop(&self, session_id: &str) -> impl Future<Output = Outcome> + Send {
        self.idle_after(session_id, |client, id| async move {
            client.stop(&id, None).await.map(|_| ())
        })
    }

    /// Ends a session's agent, for a new one with the next message.
    pub fn restart(&self, session_id: &str) -> impl Future<Output = Outcome> + Send {
        self.idle_after(session_id, |client, id| async move {
            client.restart_session(&id).await
        })
    }

    /// As [`restart`](Self::restart), and the agent starts a new
    /// conversation. The app asks the user first.
    pub fn reset(&self, session_id: &str) -> impl Future<Output = Outcome> + Send {
        self.idle_after(session_id, |client, id| async move {
            client.reset_session(&id).await
        })
    }

    fn idle_after<F>(
        &self,
        session_id: &str,
        call: impl FnOnce(Client, String) -> F + Send + 'static,
    ) -> impl Future<Output = Outcome> + Send
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        let id = session_id.to_owned();
        self.command(move |core, answer| {
            let call = call(core.client.clone(), id.clone());
            core.calls.start(call, move |core, done| {
                if done.is_ok() {
                    core.change(&id, |session| session.status = "idle".to_owned());
                }
                let _ = answer.send(done.map_err(Into::into));
            });
        })
    }

    fn command<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Core, oneshot::Sender<Outcome<T>>) + Send + 'static,
    ) -> impl Future<Output = Outcome<T>> + Send + 'static {
        let answer = self.asks.ask(step);
        async { answer.await? }
    }
}

/// Sets what was changed from `before` to `after` back in `session`, but for
/// what was changed again since.
fn take_back(session: &mut Session, before: &Session, after: &Session) {
    macro_rules! back {
        ($($field:ident),+ $(,)?) => {$(
            if session.$field == after.$field {
                session.$field.clone_from(&before.$field);
            }
        )+};
    }
    back!(
        tool,
        model_name,
        effort,
        permission_mode,
        sandbox,
        tool_overrides
    );
}

/// Whether a session is the one behind Fleet's own chat.
fn is_fleet(session: &Session) -> bool {
    session.title == FLEET_TITLE
}

fn put(names: &mut HashSet<String>, name: String, there: bool) {
    if there {
        names.insert(name);
    } else {
        names.remove(&name);
    }
}

/// The view model's state, and what keeps it up to date.
struct Core {
    client: Client,
    collation: Collation,
    options: ListOptions,
    /// In the backend's order.
    sessions: Vec<Session>,
    chats: HashMap<String, ChatGlance>,
    /// Taken off the list here. The backend may still name them for a while.
    removed: HashSet<String>,
    fleet: Option<Arc<str>>,
    loaded: bool,
    trouble: Option<Arc<str>>,
    shown: bool,
    /// The backend is being asked for the list.
    asking: bool,
    /// How many sessions' new places are being saved. Until they are, the
    /// backend's order is half the old one.
    moving: usize,
    /// Counts what was changed here, so an answer from before a change isn't
    /// taken for the state after it.
    changes: u64,
    changed: bool,
    calls: Calls<Core>,
    list: Publisher<SessionList>,
    known: Publisher<Sessions>,
}

impl Core {
    async fn run(
        mut self,
        mut asked: mpsc::UnboundedReceiver<Step<Self>>,
        mut statuses: mpsc::Receiver<StatusChange>,
    ) {
        let mut pace = Pace::default();
        let mut refresh = interval(REFRESH);
        refresh.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let due = pace.due();
            tokio::select! {
                step = asked.recv() => match step {
                    Some(step) => step(&mut self),
                    None => return,
                },
                step = self.calls.next() => step(&mut self),
                Some(change) = statuses.recv() => {
                    self.change(&change.session_id, |session| session.status = change.status);
                }
                _ = refresh.tick(), if self.shown => {
                    self.refresh();
                    // How long ago each was used goes on.
                    self.changed = true;
                }
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    self.publish();
                    pace.published(Instant::now());
                }
            }
            if std::mem::take(&mut self.changed) {
                pace.changed(Instant::now());
            }
        }
    }

    fn publish(&self) {
        let known = self.sessions.iter().cloned().map(Arc::new).collect();
        self.known.publish(Sessions(Arc::new(known)));
        let (places, entries) = self.entries();
        self.list.publish(SessionList {
            entries: Arc::new(entries),
            places: Arc::new(places),
            options: Arc::new(self.options.clone()),
            fleet: self.fleet.clone(),
            loaded: self.loaded,
            trouble: self.trouble.clone(),
        });
    }

    fn entries(&self) -> (Vec<Place>, Vec<Arc<Entry>>) {
        let mut options = self.options.clone();
        options
            .hidden
            .extend(self.fleet.as_deref().map(str::to_owned));
        let listing = Listing {
            now: i64::try_from(now_ms()).unwrap_or(i64::MAX),
            chats: &self.chats,
            options: &options,
            collation: &self.collation,
        };
        let sorted = listing.sort(&self.sessions);
        (sorted.places(), listing.entries(&sorted))
    }

    fn refresh(&mut self) {
        if self.asking || self.moving > 0 {
            return;
        }
        self.asking = true;
        let client = self.client.clone();
        let changes = self.changes;
        self.calls.start(
            async move { client.sessions(false).await },
            move |core, listed| {
                core.asking = false;
                match listed {
                    // Asked before something was changed here: it may not have
                    // the change yet.
                    Ok(_) if core.changes != changes => core.refresh(),
                    Ok(sessions) => core.listed(sessions),
                    Err(error) => core.trouble = Some(error.to_string().into()),
                }
                core.changed = true;
            },
        );
    }

    /// Takes the backend's list over.
    fn listed(&mut self, mut sessions: Vec<Session>) {
        let ids: HashSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        // The backend knows of a removal once it no longer names the session.
        self.removed.retain(|id| ids.contains(id.as_str()));
        if !self
            .fleet
            .as_deref()
            .is_some_and(|fleet| ids.contains(fleet))
        {
            let fleet = sessions.iter().find(|session| is_fleet(session));
            self.fleet = fleet.map(|session| session.id.as_str().into());
        }
        sessions.retain(|session| !self.removed.contains(&session.id));
        self.sessions = sessions;
        self.loaded = true;
        self.trouble = None;
    }

    /// Changes a session here, as the backend has or will.
    fn change(&mut self, id: &str, change: impl FnOnce(&mut Session)) {
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
            change(session);
            self.changes += 1;
            self.changed = true;
        }
    }

    fn add(&mut self, session: Session) {
        if self.sessions.iter().all(|had| had.id != session.id) {
            if self.fleet.is_none() && is_fleet(&session) {
                self.fleet = Some(session.id.as_str().into());
            }
            self.sessions.push(session);
            self.changes += 1;
            self.changed = true;
        }
    }

    fn remove(&mut self, id: &str) {
        self.sessions.retain(|session| session.id != id);
        self.chats.remove(id);
        self.removed.insert(id.to_owned());
        self.changed = true;
    }

    fn pin(&mut self, id: String, pinned: bool, answer: oneshot::Sender<Outcome>) {
        let client = self.client.clone();
        let call = async move {
            let change = SessionChange {
                pinned: Some(pinned),
                ..SessionChange::default()
            };
            (client.update_session(&id, &change).await, id)
        };
        self.calls.start(call, move |core, (done, id)| {
            if done.is_ok() {
                core.change(&id, |session| session.pinned = pinned);
            }
            let _ = answer.send(done.map(|_| ()).map_err(Into::into));
        });
    }

    fn rename(&mut self, id: String, title: String, answer: oneshot::Sender<Outcome>) {
        let client = self.client.clone();
        let call = async move {
            let change = SessionChange {
                title: Some(title.clone()),
                ..SessionChange::default()
            };
            (client.update_session(&id, &change).await, id, title)
        };
        self.calls.start(call, |core, (done, id, title)| {
            if done.is_ok() {
                core.change(&id, |session| session.title = title);
            }
            let _ = answer.send(done.map(|_| ()).map_err(Into::into));
        });
    }

    fn set_up(&mut self, id: String, change: SessionChange, answer: oneshot::Sender<Outcome>) {
        let before = self.sessions.iter().find(|s| s.id == id).cloned();
        self.change(&id, |session| change.apply(session));
        let after = self.sessions.iter().find(|s| s.id == id).cloned();
        let client = self.client.clone();
        let call = async move { (client.update_session(&id, &change).await, id) };
        self.calls.start(call, move |core, (done, id)| {
            if let (Err(_), Some(before), Some(after)) = (&done, before, after) {
                core.change(&id, |session| take_back(session, &before, &after));
            }
            let _ = answer.send(done.map(|_| ()).map_err(Into::into));
        });
    }

    fn drop_on(&mut self, dragged: String, target: &str, answer: oneshot::Sender<Outcome>) {
        let (order, pinned) = match plan_drop(&self.entries().0, &dragged, target) {
            Drop::Nothing | Drop::Refused => {
                let _ = answer.send(Ok(()));
                return;
            }
            Drop::Reorder { order } => (order, None),
            Drop::Pin { order } => (order, Some(true)),
            Drop::Unpin { order } => (order, Some(false)),
        };
        // At once here, then one by one on the backend.
        if let Some(pinned) = pinned {
            self.change(&dragged, |session| session.pinned = pinned);
        }
        let places: HashMap<&str, i64> = order.iter().map(String::as_str).zip(0..).collect();
        let place = |session: &Session| places.get(session.id.as_str()).copied();
        // Those the search leaves out keep their place among the rest.
        let slots: Vec<usize> = (0..self.sessions.len())
            .filter(|at| place(&self.sessions[*at]).is_some())
            .collect();
        let mut moved: Vec<Session> = slots.iter().map(|at| self.sessions[*at].clone()).collect();
        moved.sort_by_key(place);
        for (at, mut session) in slots.into_iter().zip(moved) {
            session.order_idx = place(&session).unwrap_or(session.order_idx);
            self.sessions[at] = session;
        }
        self.changes += 1;
        self.changed = true;
        self.moving += 1;

        let client = self.client.clone();
        let call = async move {
            let mut failed = 0;
            for (place, id) in (0..).zip(&order) {
                let change = SessionChange {
                    order_idx: Some(place),
                    pinned: pinned.filter(|_| *id == dragged),
                    ..SessionChange::default()
                };
                failed += usize::from(client.update_session(id, &change).await.is_err());
            }
            (failed, order.len())
        };
        self.calls.start(call, |core, (failed, all)| {
            core.moving -= 1;
            core.refresh();
            let _ = answer.send(match failed {
                0 => Ok(()),
                failed => Err(CommandError::PartlyMoved { failed, all }),
            });
        });
    }
}
