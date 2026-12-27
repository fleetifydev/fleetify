//! The services that route, and what the user changes about them in the
//! settings (`hooks/use-router-config.ts`, `routers/router-card.tsx`). One for
//! the whole app: what was begun goes on when the page closes. What an error
//! says is for the user.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::routers;
use fleetify_viewmodel::settings::providers::why;
use fleetify_viewmodel::settings::routers::{Draft, Role, Routers, Saving, Service};
use tokio::runtime::Handle;
use tokio::sync::watch;

/// What is said where nothing says why a service couldn't be connected.
pub const NOT_CONNECTED: &str = "Connection failed";

/// Cheap to clone.
#[derive(Clone)]
pub struct RouterServices {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    services: Arc<dyn DesktopHost>,
    runtime: Handle,
    routers: watch::Sender<Option<Arc<Routers>>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// How often the services were read, and which of the readings shows.
    asked: usize,
    shown: usize,
    turned: Option<Turned>,
    /// Those that were connected for the first time and haven't accepted a key
    /// yet: they are still to be put to use.
    unproven: HashSet<String>,
}

/// What smart routing was turned to, until a reading knows of it.
struct Turned {
    is_on: bool,
    /// The first reading that does. `None` until it is saved.
    known_by: Option<usize>,
}

impl RouterServices {
    pub fn new(client: Client, services: Arc<dyn DesktopHost>, runtime: Handle) -> Self {
        Self {
            kept: Arc::new(Kept {
                client,
                services,
                runtime,
                routers: watch::Sender::default(),
                state: Mutex::default(),
            }),
        }
    }

    /// The services, once they were read.
    pub fn routers(&self) -> watch::Receiver<Option<Arc<Routers>>> {
        self.kept.routers.subscribe()
    }

    /// The service `id`, as it was read last.
    pub fn service(&self, id: &str) -> Option<Service> {
        let routers = self.kept.routers.borrow();
        let mut services = routers.as_ref()?.services.iter();
        services.find(|service| service.id == id).cloned()
    }

    /// Reads the services. Returns once they are known.
    pub async fn read(&self) {
        let asked = {
            let mut state = self.state();
            state.asked += 1;
            state.asked
        };
        let answer = routers::list_routers(&*self.kept.services).await;
        let mut routers: Routers = serde_json::from_value(answer).unwrap_or_else(|error| {
            tracing::warn!(%error, "the routers can't be read");
            Routers::default()
        });
        let mut state = self.state();
        // One that was asked for later knows more.
        if asked < state.shown {
            return;
        }
        state.shown = asked;
        if let Some(Turned { is_on, known_by }) = state.turned {
            if known_by.is_some_and(|known_by| asked >= known_by) {
                state.turned = None;
            } else {
                routers.enabled = is_on;
            }
        }
        self.kept.routers.send_replace(Some(Arc::new(routers)));
    }

    /// Turns smart routing on or off, which shows at once. One turn is saved
    /// after the other, so the last one stays.
    pub fn turn(&self, is_on: bool) {
        let is_saving = {
            let mut state = self.state();
            let turned = Turned {
                is_on,
                known_by: None,
            };
            let before = state.turned.replace(turned);
            self.kept.routers.send_modify(|routers| {
                if let Some(routers) = routers {
                    Arc::make_mut(routers).enabled = is_on;
                }
            });
            before.is_some_and(|before| before.known_by.is_none())
        };
        if !is_saving {
            let this = self.clone();
            self.kept
                .runtime
                .spawn(async move { this.save_turns(is_on).await });
        }
    }

    async fn save_turns(&self, mut is_on: bool) {
        loop {
            routers::set_master_toggle(&*self.kept.services, is_on).await;
            let mut state = self.state();
            let known_by = state.asked + 1;
            match &mut state.turned {
                Some(turned) if turned.is_on != is_on => is_on = turned.is_on,
                Some(turned) => {
                    turned.known_by = Some(known_by);
                    break;
                }
                None => break,
            }
        }
        self.read().await;
    }

    /// Has the service `id` pick the model, or carry the calls.
    ///
    /// # Errors
    ///
    /// When that couldn't be saved.
    pub async fn put_to_use(&self, role: Role, id: String) -> Result<(), String> {
        let service = self.service(&id);
        let answer = routers::set_active(&*self.kept.services, role.id().to_owned(), id).await;
        if answer["ok"] != true {
            let name = service.as_ref().map_or("", Service::short_name);
            return Err(why(&answer, &format!("Couldn't switch to {name}")));
        }
        self.read().await;
        Ok(())
    }

    /// Connects the service `id` as the form has it, or saves what is new in
    /// that. One that is connected for the first time is put to use where only
    /// what is built in does that now.
    ///
    /// # Errors
    ///
    /// When something is missing, when it couldn't be saved, or when the
    /// service doesn't accept its key, which is kept all the same.
    pub async fn save(&self, id: &str, draft: Draft) -> Result<(), String> {
        let service = self.service(id).ok_or(NOT_CONNECTED)?;
        let details = match draft.saving(&service) {
            Saving::Refused(why) => return Err(why),
            Saving::NeedsKey(why) => return Err(why.to_owned()),
            Saving::Nothing => return Ok(()),
            Saving::Model => None,
            Saving::Connect(details) => Some(details),
        };
        let saved = self.store(&service, draft, details).await;
        self.read().await;
        saved
    }

    async fn store(
        &self,
        service: &Service,
        draft: Draft,
        details: Option<serde_json::Value>,
    ) -> Result<(), String> {
        let (services, id) = (&*self.kept.services, &service.id);
        let model = draft.new_model(service).map(str::to_owned);
        let has_new_key = details.is_some();
        if has_new_key && !service.connected {
            self.state().unproven.insert(id.clone());
        }
        if let Some(details) = details {
            let answer = routers::connect(services, id.clone(), draft.key, details).await;
            if answer["ok"] != true {
                return Err(why(&answer, NOT_CONNECTED));
            }
        }
        if let Some(model) = model {
            let set = self.kept.client.set_routing_model(id, &model).await;
            set.map_err(|error| error.to_string())?;
        }
        if !has_new_key {
            return Ok(());
        }
        // A key that is saved needn't be one that works.
        let answer = routers::test_router(services, id.clone()).await;
        if answer["ok"] != true {
            let more = match answer["error"].as_str() {
                Some(why) if !why.is_empty() => format!(": {why}"),
                _ => ".".to_owned(),
            };
            let name = &service.name;
            return Err(format!("Connected, but {name} didn't accept the key{more}"));
        }
        // The test can take a while: another one may have been put to use since,
        // or this one left.
        self.read().await;
        if let Some(role) = self.first_use(id) {
            routers::set_active(services, role.id().to_owned(), id.clone()).await;
        }
        self.state().unproven.remove(id);
        Ok(())
    }

    /// What the service `id` is to be put to use as, now that it accepts a key.
    fn first_use(&self, id: &str) -> Option<Role> {
        if !self.state().unproven.contains(id) {
            return None;
        }
        let service = self.service(id).filter(|service| service.connected)?;
        self.kept.routers.borrow().as_ref()?.first_use(&service)
    }

    /// Leaves the service `id`, and forgets its key.
    pub async fn disconnect(&self, id: String) {
        routers::disconnect(&*self.kept.services, id.clone()).await;
        self.state().unproven.remove(&id);
        self.read().await;
    }

    /// The model that the service `id` decides with, or its usual one. Nothing
    /// where that can't be set, or can't be read.
    pub async fn routing_model(&self, id: &str) -> Option<String> {
        let model = self.service(id)?.routing_model()?;
        match self.kept.client.routing_models().await {
            Ok(saved) => Some(model.in_use(saved.get(id).map(String::as_str))),
            Err(error) => {
                tracing::warn!(%error, "the routing models can't be read");
                None
            }
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two uses, whoever panicked with it.
        let state = self.kept.state.lock();
        state.unwrap_or_else(PoisonError::into_inner)
    }
}

/// Enough of the saved key of the service `id` to know it by.
pub async fn key_preview(id: String) -> Option<String> {
    let answer = routers::get_key_preview(id).await;
    answer["preview"].as_str().map(str::to_owned)
}
