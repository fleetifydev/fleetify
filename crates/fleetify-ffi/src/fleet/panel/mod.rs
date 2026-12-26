//! Fleet's panel beside its page. Swift holds one from when it first opens the
//! panel until it leaves the page. It has it [`look`](FleetPanel::look)
//! whenever something may have changed, and after what the user does in it.
//!
//! It reads what the sessions did only while it [is shown](FleetPanel::set_shown).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::{Attachment, Session};
use fleetify_client::Client;
use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::fleet::in_fleet;
use fleetify_viewmodel::fleet::panel::ask::{sees_elsewhere, Questions, CATCH_UP, HINT};
use fleetify_viewmodel::fleet::panel::memory::{
    Change, Due, Memory, DETAIL_HINT, NAME, TITLE_HINT,
};
use fleetify_viewmodel::fleet::panel::read::{read, EVERY};
use fleetify_viewmodel::fleet::panel::{
    asks_to_archive, asks_to_stop, is_running, width, Ledger, Panel,
};
use fleetify_viewmodel::fleet::turn::FleetMode;
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::sleep;

use self::shown::{FleetPanelLook, FleetPanelRow, FleetSessionPage};
use super::{unix_now, FleetMap};
use crate::core::Core;
use crate::running::Running;
use crate::updates::Updates;

pub(crate) mod shown;

/// What the panel says that never changes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPanelWords {
    /// What the field for a question says while it is empty, and what "Catch me
    /// up" writes into it.
    pub question_hint: String,
    pub catch_up: String,
    /// The name of what Fleet keeps about the user, and what the fields for a
    /// new one say while they are empty.
    pub memory: String,
    pub title_hint: String,
    pub detail_hint: String,
}

#[uniffi::export]
pub fn fleet_panel_words() -> FleetPanelWords {
    FleetPanelWords {
        question_hint: HINT.to_owned(),
        catch_up: CATCH_UP.to_owned(),
        memory: NAME.to_owned(),
        title_hint: TITLE_HINT.to_owned(),
        detail_hint: DETAIL_HINT.to_owned(),
    }
}

/// How wide the panel is in a window `whole` points wide with a sidebar of
/// `sidebar` points, when it is to be `wanted` wide.
#[uniffi::export]
pub fn fleet_panel_width(wanted: Option<f64>, whole: f64, sidebar: f64) -> f64 {
    let wanted = wanted.map(|wanted| wanted as f32);
    width(wanted, whole as f32, sidebar as f32).into()
}

/// Asks the user whether to stop so many sessions.
#[uniffi::export]
pub fn asks_to_stop_sessions(count: u32) -> String {
    asks_to_stop(count as usize)
}

/// The same about archiving those that nobody touched for a day.
#[uniffi::export]
pub fn asks_to_archive_sessions(count: u32) -> String {
    asks_to_archive(count as usize)
}

/// How a change of what Fleet keeps went.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetMemoryChange {
    /// There was nothing to change.
    Nothing,
    Made,
    Failed {
        title: String,
        why: String,
    },
}

/// See the module's words.
#[derive(uniffi::Object)]
pub struct FleetPanel {
    /// It knows the servers that the sessions' tools are on.
    map: Arc<FleetMap>,
    vm: SessionListVm,
    list: Updates<SessionList>,
    sessions: Updates<Sessions>,
    remembered: UiStateStore,
    reading: Mutex<Option<Running>>,
    inside: Arc<Inside>,
}

/// What it shares with those who read for it.
struct Inside {
    state: Mutex<State>,
    has_news: Notify,
    is_over: AtomicBool,
    client: Client,
    runtime: Handle,
}

#[derive(Default)]
struct State {
    ledger: Ledger,
    questions: Questions,
    memory: Memory,
    /// The session whose page is open.
    page: Option<String>,
    /// What is attached to those whose page was opened and that aren't on the
    /// map, once that was asked for.
    attached: HashMap<String, Vec<Attachment>>,
    /// The sessions whose turns are being stopped.
    stopping: HashSet<String>,
    /// What Swift was told.
    given: Option<FleetPanelLook>,
}

impl Inside {
    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let changed = change(&mut self.state());
        self.has_news.notify_one();
        changed
    }

    /// Reads what Fleet keeps if that is `due`, and again as long as it is.
    fn read_memory(self: &Arc<Self>, due: Option<Due>) {
        let Some(mut due) = due else { return };
        let this = self.clone();
        self.runtime.spawn(async move {
            loop {
                let kept = match due.read(&this.client).await {
                    Ok(kept) => Some(kept),
                    Err(error) => {
                        tracing::warn!(%error, "couldn't read what Fleet keeps");
                        None
                    }
                };
                match this.change(|state| state.memory.take(due, kept)) {
                    Some(again) => due = again,
                    None => return,
                }
            }
        });
    }
}

#[uniffi::export]
impl Core {
    /// Opens Fleet's panel beside the page with a map.
    pub fn fleet_panel(&self, map: Arc<FleetMap>) -> FleetPanel {
        let vm = self.view_models.sessions.clone();
        FleetPanel {
            map,
            list: Updates::of(vm.list()),
            sessions: Updates::of(vm.sessions()),
            vm,
            remembered: self.remembered.clone(),
            reading: Mutex::new(None),
            inside: Arc::new(Inside {
                state: Mutex::default(),
                has_news: Notify::new(),
                is_over: AtomicBool::new(false),
                client: self.link.client().clone(),
                runtime: self.link.handle().clone(),
            }),
        }
    }
}

impl Drop for FleetPanel {
    fn drop(&mut self) {
        self.close();
    }
}

#[uniffi::export]
impl FleetPanel {
    // ── What it shows ──

    /// Returns once something came that [`look`](Self::look) may show. False
    /// once the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let inside = &self.inside;
        if inside.is_over.load(Ordering::Acquire) {
            return false;
        }
        let goes_on = tokio::select! {
            () = inside.has_news.notified() => true,
            list = self.list.next() => list.is_some(),
            sessions = self.sessions.next() => sessions.is_some(),
        };
        goes_on && !inside.is_over.load(Ordering::Acquire)
    }

    /// Ends the reads, and the wait of whoever waits.
    pub fn close(&self) {
        self.inside.is_over.store(true, Ordering::Release);
        self.set_shown(false);
        self.list.close();
        self.sessions.close();
        self.inside.has_news.notify_one();
    }

    /// Whether it can be seen. It reads what the sessions did while it can.
    pub fn set_shown(&self, is_shown: bool) {
        let is_shown = is_shown && !self.inside.is_over.load(Ordering::Acquire);
        let mut reading = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_shown {
            *reading = None;
        } else if reading.is_none() {
            let (inside, vm) = (self.inside.clone(), self.vm.clone());
            let reads = self.inside.runtime.spawn(async move {
                loop {
                    let ids = {
                        let (list, sessions) = (vm.list().snapshot(), vm.sessions().snapshot());
                        let ids = in_fleet(&sessions.0, &list);
                        ids.map(|session| session.id.clone()).collect()
                    };
                    let read = read(&inside.client, ids).await;
                    inside.change(|state| state.ledger.take(read));
                    sleep(EVERY).await;
                }
            });
            *reading = Some(reads.into());
        }
    }

    /// What it shows now, if that is something new.
    pub fn look(&self) -> Option<FleetPanelLook> {
        let mut state = self.inside.state();
        let look = self.tell(&state, |panel| self.look_at(&state, panel));
        if state.given.as_ref() == Some(&look) {
            return None;
        }
        state.given = Some(look.clone());
        Some(look)
    }

    /// Opens the page of a session over the list.
    pub fn open(&self, session_id: String) {
        let is_known = {
            let facts = self.map.follower.board.facts();
            facts.attached.contains_key(&session_id)
        };
        let mut state = self.inside.state();
        state.page = Some(session_id.clone());
        if is_known || state.attached.contains_key(&session_id) {
            return;
        }
        let inside = self.inside.clone();
        self.inside.runtime.spawn(async move {
            // Without an answer their tools are named by the servers' slugs.
            if let Ok(attached) = inside.client.attached_servers(&session_id).await {
                inside.change(|state| state.attached.insert(session_id, attached));
            }
        });
    }

    pub fn close_page(&self) {
        self.inside.state().page = None;
    }

    // ── What is done to the sessions ──

    /// The sessions whose turns this app can stop.
    pub fn running(&self) -> Vec<String> {
        self.tell(&self.inside.state(), |panel| panel.running())
    }

    /// The idle sessions that nobody touched for a day.
    pub fn untouched(&self) -> Vec<String> {
        self.tell(&self.inside.state(), |panel| panel.untouched())
    }

    /// Stops the turn of the session whose page is open.
    pub fn stop(&self) {
        let mut state = self.inside.state();
        let Some(id) = state.page.clone() else { return };
        if !state.stopping.insert(id.clone()) {
            return;
        }
        let (inside, stopped) = (self.inside.clone(), self.vm.stop(&id));
        self.inside.runtime.spawn(async move {
            if let Err(error) = stopped.await {
                tracing::warn!(%error, "couldn't stop a session");
            }
            inside.change(|state| state.stopping.remove(&id));
        });
    }

    // ── Fleet itself ──

    /// Puts what was `written` to Fleet as a question about the sessions. True
    /// once it answered.
    pub async fn ask(&self, written: String) -> bool {
        let inside = &self.inside;
        let Some(question) = inside.change(|state| state.questions.ask(&written)) else {
            return false;
        };
        let client = inside.client.clone();
        let sees = inside
            .runtime
            .spawn(async move { sees_elsewhere(&client).await });
        let sees = sees.await.unwrap_or(false);
        let snapshot = self.tell(&inside.state(), |panel| panel.snapshot(sees));
        let client = inside.client.clone();
        let answer = inside
            .runtime
            .spawn(async move { client.ask_fleet(&question, &snapshot).await });
        let answer = match answer.await {
            Ok(Ok(answer)) => Some(answer),
            Ok(Err(error)) => {
                tracing::warn!(%error, "couldn't ask Fleet");
                None
            }
            Err(error) => {
                tracing::error!(%error, "a question to Fleet ended");
                None
            }
        };
        let is_answered = answer.is_some();
        inside.change(|state| state.questions.take(answer));
        is_answered
    }

    /// The user looks at what Fleet knows about them.
    pub fn open_memory(&self) {
        let due = self.inside.state().memory.open();
        self.inside.read_memory(due);
    }

    pub async fn forget(&self, id: String) -> FleetMemoryChange {
        self.carry_out(|memory| Some(memory.forget(&id))).await
    }

    /// Has what Fleet keeps as `id` say what was `written`.
    pub async fn correct(&self, id: String, written: String) -> FleetMemoryChange {
        self.carry_out(|memory| memory.correct(&id, &written)).await
    }

    pub async fn add(&self, title: String, detail: String) -> FleetMemoryChange {
        self.carry_out(|memory| memory.add(&title, &detail)).await
    }
}

impl FleetPanel {
    async fn carry_out(
        &self,
        start: impl FnOnce(&mut Memory) -> Option<Change>,
    ) -> FleetMemoryChange {
        let inside = &self.inside;
        let Some(change) = inside.change(|state| start(&mut state.memory)) else {
            return FleetMemoryChange::Nothing;
        };
        let (client, wanted) = (inside.client.clone(), change.clone());
        let changed = inside
            .runtime
            .spawn(async move { wanted.carry_out(&client).await });
        let why = match changed.await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(error) => Some(error.to_string()),
        };
        let due = inside.change(|state| state.memory.end(&change, why.is_none()));
        inside.read_memory(due);
        let Some(why) = why else {
            return FleetMemoryChange::Made;
        };
        tracing::warn!(%why, "couldn't change what Fleet keeps");
        FleetMemoryChange::Failed {
            title: change.failed().to_owned(),
            why,
        }
    }

    /// Has `tell` say something of the sessions and what is known of them.
    fn tell<T>(&self, state: &State, tell: impl FnOnce(&Panel) -> T) -> T {
        let (list, sessions) = (self.vm.list().snapshot(), self.vm.sessions().snapshot());
        let sessions: Vec<&Session> = in_fleet(&sessions.0, &list).map(AsRef::as_ref).collect();
        tell(&Panel {
            now: unix_now(),
            sessions: &sessions,
            ledger: &state.ledger,
            fleet: list.fleet.as_deref(),
        })
    }

    fn look_at(&self, state: &State, panel: &Panel) -> FleetPanelLook {
        let facts = self.map.follower.board.facts();
        let server_name = |id: &str, slug: &str| {
            let attached = facts.attached.get(id).or_else(|| state.attached.get(id));
            let mut attached = attached.into_iter().flatten();
            let server = attached.find(|server| server.slug == slug);
            server.map_or(slug, |server| &server.server.name).to_owned()
        };
        let page = state.page.as_deref().and_then(|id| {
            let page = panel.page(id, |slug| server_name(id, slug))?;
            let session = panel.sessions.iter().find(|session| session.id == id);
            Some(FleetSessionPage::of(
                page,
                panel.fleet,
                session.is_some_and(|session| is_running(session)),
                state.stopping.contains(id),
            ))
        });
        let rows = panel.rows().into_iter();
        FleetPanelLook {
            figures: panel.figures().into(),
            can_stop: !panel.running().is_empty(),
            can_archive: !panel.untouched().is_empty(),
            has_fleet: self.remembered.get().fleet_mode != FleetMode::Manual,
            remarks: panel.remarks().into_iter().map(Into::into).collect(),
            router: panel.router().into_iter().map(Into::into).collect(),
            rows: rows
                .map(|row| FleetPanelRow::of(row, panel.fleet))
                .collect(),
            news: panel
                .news(server_name)
                .into_iter()
                .map(Into::into)
                .collect(),
            page,
            questions: (&state.questions).into(),
            memory: (&state.memory).into(),
        }
    }
}
