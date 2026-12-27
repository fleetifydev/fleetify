//! What Fleet's page says beside the map: which programs there are to start
//! with, that Fleet is free for now, and whether the sessions that are open in
//! other apps should show.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fleetify_client::protocol::ElsewhereQuestion;
use fleetify_client::Client;
use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::agents::{AgentsVm, Kind, Lineup};
use fleetify_viewmodel::settings::providers::Scan;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::sleep;

use super::state::counted;
use crate::core::Core;
use crate::running::Running;
use crate::updates::Updates;

/// How often it looks again for sessions in other apps while the question
/// stands: each time starts the agents' programs.
const LOOKS: Duration = Duration::from_secs(15);

/// What Fleet's page says beside the map, at one moment.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetGreeting {
    /// The programs that this computer has. `None` until it was searched.
    pub programs: Option<Vec<FleetProgram>>,
    /// Fleet is free for now.
    pub is_early: bool,
    /// The user has yet to read that.
    pub tells_plan: bool,
    /// How many sessions are open in other apps, while the user is to say if
    /// they should show.
    pub elsewhere: u32,
    /// What the user said to that is on its way.
    pub is_answering: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetProgram {
    /// The agent's.
    pub id: String,
    pub name: String,
    pub is_signed_out: bool,
}

/// The programs that were found, in the order that the settings have.
fn programs(lineup: &Lineup, scan: &Scan) -> Option<Vec<FleetProgram>> {
    scan.agents.as_ref()?;
    let agents = lineup.agents.iter();
    let agents = agents.filter(|agent| agent.spec.kind == Kind::Cli);
    let found = agents.filter_map(|agent| {
        let found = scan.of(&agent.spec.id).filter(|found| found.installed)?;
        Some(FleetProgram {
            id: agent.spec.id.clone(),
            name: agent.spec.display_name.clone(),
            is_signed_out: found.auth_required && !found.authenticated,
        })
    });
    Some(found.collect())
}

/// The same for as long as a window shows Fleet's page.
#[derive(uniffi::Object)]
pub struct FleetWelcome {
    client: Client,
    agents: AgentsVm,
    remembered: UiStateStore,
    runtime: Handle,
    lineup: Updates<Lineup>,
    question: Arc<watch::Sender<Question>>,
    /// Asks how many are open, until the user has answered.
    looks: Arc<Mutex<Option<Running>>>,
    /// Held by whoever waits for the next one.
    seen: tokio::sync::Mutex<Seen>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Question {
    open: u32,
    is_answering: bool,
}

struct Seen {
    scan: watch::Receiver<Scan>,
    question: watch::Receiver<Question>,
    told: Option<FleetGreeting>,
}

#[uniffi::export]
impl Core {
    /// What Fleet's page says beside the map.
    pub fn fleet_welcome(&self) -> FleetWelcome {
        let agents = self.view_models.agents.clone();
        let (client, runtime) = (self.link.client().clone(), self.link.handle().clone());
        let (question, seen) = watch::channel(Question::default());
        let question = Arc::new(question);
        let looks = runtime.spawn(look(client.clone(), question.clone()));
        FleetWelcome {
            client,
            lineup: Updates::of(agents.lineup()),
            agents,
            remembered: self.remembered.clone(),
            runtime,
            question,
            looks: Arc::new(Mutex::new(Some(looks.into()))),
            seen: tokio::sync::Mutex::new(Seen {
                scan: self.agent_setup.scan(),
                question: seen,
                told: None,
            }),
        }
    }
}

/// Asks how many sessions are open in other apps, until there is nothing to ask
/// the user about them.
async fn look(client: Client, question: Arc<watch::Sender<Question>>) {
    loop {
        if let Ok(ElsewhereQuestion { ask, open }) = client.asks_about_elsewhere().await {
            let open = if ask { open.unwrap_or_default() } else { 0 };
            question.send_modify(|now| now.open = counted(open));
            if !ask {
                return;
            }
        }
        sleep(LOOKS).await;
    }
}

#[uniffi::export]
impl FleetWelcome {
    /// What there is to say once something of it is new, at first at once.
    /// Nothing once the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> Option<FleetGreeting> {
        let mut seen = self.seen.lock().await;
        let Seen {
            scan,
            question,
            told,
        } = &mut *seen;
        loop {
            let goes_on = tokio::select! {
                lineup = self.lineup.next() => lineup.is_some(),
                changed = scan.changed() => changed.is_ok(),
                changed = question.changed() => changed.is_ok(),
            };
            if !goes_on {
                return None;
            }
            let lineup = self.agents.lineup().snapshot();
            let is_early = lineup.features.early_access;
            let asked = *question.borrow();
            let now = FleetGreeting {
                programs: programs(&lineup, &scan.borrow()),
                is_early,
                tells_plan: is_early && !self.remembered.get().knows_plan,
                elsewhere: asked.open,
                is_answering: asked.is_answering,
            };
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    /// The user has read that Fleet is free for now.
    pub fn know_plan(&self) {
        self.remembered.update(|kept| kept.knows_plan = true);
        self.question.send_modify(|_| ());
    }

    /// Whether the sessions that are open in other apps should show.
    pub fn show_elsewhere(&self, shows: bool) {
        let is_first = self.question.send_if_modified(|now| {
            let was_answering = std::mem::replace(&mut now.is_answering, true);
            !was_answering
        });
        if !is_first {
            return;
        }
        let (client, question) = (self.client.clone(), self.question.clone());
        let looks = self.looks.clone();
        self.runtime.spawn(async move {
            let is_told = client.show_elsewhere(shows).await.is_ok();
            if is_told {
                *held(&looks) = None;
            }
            question.send_modify(|now| {
                now.is_answering = false;
                if is_told {
                    now.open = 0;
                }
            });
        });
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        *held(&self.looks) = None;
        self.lineup.close();
    }
}

fn held(looks: &Mutex<Option<Running>>) -> MutexGuard<'_, Option<Running>> {
    looks.lock().unwrap_or_else(PoisonError::into_inner)
}
