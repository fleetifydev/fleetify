//! What Settings → Routers shows: whether tasks are routed, what picks the
//! model and what carries the calls, and the services for it. Their keys go one
//! way, to the core, and none is ever noted.

use std::sync::Arc;

use fleetify_host::router_services::{self, RouterServices, NOT_CONNECTED};
use fleetify_viewmodel::settings::routers as vm;
use fleetify_viewmodel::settings::routers::{Routers, Saving, Service};
use tokio::sync::{watch, Notify};

use crate::core::Core;

/// What a service can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RouterRole {
    /// Picks the agent and the model for a task.
    Decision,
    /// Carries the calls to the providers.
    Proxy,
}

impl From<vm::Role> for RouterRole {
    fn from(role: vm::Role) -> Self {
        match role {
            vm::Role::Decision => Self::Decision,
            vm::Role::Proxy => Self::Proxy,
        }
    }
}

impl From<RouterRole> for vm::Role {
    fn from(role: RouterRole) -> Self {
        match role {
            RouterRole::Decision => Self::Decision,
            RouterRole::Proxy => Self::Proxy,
        }
    }
}

/// Where a service runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RouterMode {
    /// At the address it is known by.
    Managed,
    /// At one of the user's.
    SelfHosted,
}

impl From<vm::Mode> for RouterMode {
    fn from(mode: vm::Mode) -> Self {
        match mode {
            vm::Mode::Managed => Self::Managed,
            vm::Mode::SelfHosted => Self::SelfHosted,
        }
    }
}

impl From<RouterMode> for vm::Mode {
    fn from(mode: RouterMode) -> Self {
        match mode {
            RouterMode::Managed => Self::Managed,
            RouterMode::SelfHosted => Self::SelfHosted,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RouterStanding {
    BuiltIn,
    Connected,
    NeedsSetup,
}

impl From<vm::Standing> for RouterStanding {
    fn from(standing: vm::Standing) -> Self {
        match standing {
            vm::Standing::BuiltIn => Self::BuiltIn,
            vm::Standing::Connected => Self::Connected,
            vm::Standing::NeedsSetup => Self::NeedsSetup,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterSettings {
    /// Whether tasks are routed.
    pub is_on: bool,
    /// What is said of that.
    pub about: String,
    pub roles: Vec<RouterRoleSetting>,
    pub services: Vec<RouterService>,
}

/// What picks the model, or what carries the calls.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterRoleSetting {
    pub role: RouterRole,
    pub name: String,
    pub about: String,
    pub choices: Vec<RouterChoice>,
}

/// A service that can be put to use.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterChoice {
    pub id: String,
    pub name: String,
    pub is_picked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterService {
    pub id: String,
    pub name: String,
    /// In a line. It can be empty.
    pub summary: String,
    /// In full. It can be empty.
    pub about: String,
    pub roles: Vec<RouterServiceRole>,
    /// Nothing for one that can't be connected.
    pub standing: Option<RouterStanding>,
    /// The page with its keys.
    pub keys_page: Option<String>,
    /// How it can be connected.
    pub modes: Vec<RouterModeChoice>,
    /// How it is connected, or would be at first.
    pub mode: RouterMode,
    /// The address that was saved for it, or nothing.
    pub base_url: String,
    pub example_url: String,
    /// The model it decides with, if that can be set.
    pub model: Option<RoutingModelSetting>,
}

/// What a service can do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterServiceRole {
    pub name: String,
    /// It does that now.
    pub is_on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterModeChoice {
    pub mode: RouterMode,
    pub name: String,
    /// What connecting it like that takes.
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutingModelSetting {
    pub name: String,
    /// What the empty field shows.
    pub example: String,
    pub about: String,
    /// Whether it is picked, not typed.
    pub is_picked: bool,
}

/// A model to pick.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutingModelChoice {
    pub id: String,
    pub name: String,
    /// What is said of it once it is picked.
    pub about: String,
}

/// What the form of a service has in it.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouterDraft {
    pub mode: RouterMode,
    pub key: String,
    pub base_url: String,
    pub model: String,
    /// The model that was saved, once that is known.
    pub saved_model: Option<String>,
}

/// What saving a form comes to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RouterSaving {
    /// Something is missing.
    Refused { why: String },
    /// The saved key has to be typed again.
    NeedsKey { why: String },
    /// It is as it was saved.
    Nothing,
    /// There is something to save.
    Goes,
}

impl From<RouterDraft> for vm::Draft {
    fn from(draft: RouterDraft) -> Self {
        Self {
            mode: draft.mode.into(),
            key: draft.key,
            base_url: draft.base_url,
            model: draft.model,
            saved_model: draft.saved_model,
        }
    }
}

impl From<&Service> for RouterService {
    fn from(service: &Service) -> Self {
        let about = service.about();
        let roles = vm::Role::ALL.into_iter().filter(|role| service.can(*role));
        let modes = service.modes.iter().map(|&mode| RouterModeChoice {
            mode: mode.into(),
            name: mode.name().to_owned(),
            about: service.about_mode(mode),
        });
        let model = service.routing_model().map(|model| RoutingModelSetting {
            name: model.name.to_owned(),
            example: model.example.to_owned(),
            about: model.text.to_owned(),
            is_picked: model.is_picked(),
        });
        Self {
            id: service.id.clone(),
            name: service.name.clone(),
            summary: about.summary.to_owned(),
            about: about.text.to_owned(),
            roles: roles
                .map(|role| RouterServiceRole {
                    name: role.name().to_owned(),
                    is_on: service.is_used_as(role),
                })
                .collect(),
            standing: service.standing().map(Into::into),
            keys_page: about.keys_page.map(str::to_owned),
            modes: modes.collect(),
            mode: service.mode().into(),
            base_url: service.base_url().to_owned(),
            example_url: service.example_url().to_owned(),
            model,
        }
    }
}

fn role_setting(routers: &Routers, role: vm::Role) -> RouterRoleSetting {
    let choices: Vec<_> = routers
        .choices(role)
        .map(|service| RouterChoice {
            id: service.id.clone(),
            name: service.short_name().to_owned(),
            is_picked: service.is_used_as(role),
        })
        .collect();
    RouterRoleSetting {
        role: role.into(),
        name: role.name().to_owned(),
        about: role.about(choices.len() == 1),
        choices,
    }
}

impl From<&Routers> for RouterSettings {
    fn from(routers: &Routers) -> Self {
        Self {
            is_on: routers.enabled,
            about: vm::about_routing(routers.enabled).to_owned(),
            roles: vm::Role::ALL.map(|role| role_setting(routers, role)).into(),
            services: routers.listed().map(Into::into).collect(),
        }
    }
}

/// The services that route. What was changed is in [`now`](Self::now) as soon
/// as the change returns.
#[derive(uniffi::Object)]
pub struct RouterServicesUpdates {
    services: RouterServices,
    /// Held by whoever waits for the next one.
    routers: tokio::sync::Mutex<watch::Receiver<Option<Arc<Routers>>>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// The services that route. They are read anew.
    pub fn router_services(&self) -> RouterServicesUpdates {
        let services = self.routing.clone();
        let updates = RouterServicesUpdates {
            routers: tokio::sync::Mutex::new(services.routers()),
            services: services.clone(),
            closed: Notify::new(),
        };
        self.link
            .handle()
            .spawn(async move { services.read().await });
        updates
    }

    /// Turns smart routing on or off, which shows at once.
    pub fn turn_routing(&self, on: bool) {
        self.routing.turn(on);
    }

    /// Has the service `id` do this. Returns why it couldn't.
    pub async fn use_router(&self, role: RouterRole, id: String) -> Option<String> {
        let routing = self.routing.clone();
        let used = async move { routing.put_to_use(role.into(), id).await };
        match self.done(used).await {
            Ok(used) => used.err(),
            Err(error) => Some(error.to_string()),
        }
    }

    /// Enough of the saved key of the service `id` to know it by.
    pub async fn router_key_preview(&self, id: String) -> Option<String> {
        let asked = router_services::key_preview(id);
        self.done(asked).await.ok().flatten()
    }

    /// The model that the service `id` decides with, or its usual one. Nothing
    /// where that can't be read.
    pub async fn routing_model(&self, id: String) -> Option<String> {
        let routing = self.routing.clone();
        let asked = async move { routing.routing_model(&id).await };
        self.done(asked).await.ok().flatten()
    }

    /// The models to pick from for the service `id`. One that was `saved` and
    /// isn't offered is one of them.
    pub fn routing_model_choices(&self, id: &str, saved: &str) -> Vec<RoutingModelChoice> {
        let service = self.routing.service(id);
        let model = service.and_then(|service| service.routing_model());
        let choices = model.map(|model| model.choices(saved)).unwrap_or_default();
        choices
            .into_iter()
            .map(|choice| RoutingModelChoice {
                id: choice.id,
                name: choice.name,
                about: choice.text.to_owned(),
            })
            .collect()
    }

    /// What [`save_router`](Self::save_router) would do with a form.
    pub fn router_saving(&self, id: &str, draft: RouterDraft) -> RouterSaving {
        let Some(service) = self.routing.service(id) else {
            return RouterSaving::Nothing;
        };
        match vm::Draft::from(draft).saving(&service) {
            Saving::Refused(why) => RouterSaving::Refused { why },
            Saving::NeedsKey(why) => RouterSaving::NeedsKey {
                why: why.to_owned(),
            },
            Saving::Nothing => RouterSaving::Nothing,
            Saving::Model | Saving::Connect(_) => RouterSaving::Goes,
        }
    }

    /// Connects the service `id` as its form has it, or saves what is new in
    /// that. Returns why it couldn't, or why the service refuses the key.
    pub async fn save_router(&self, id: String, draft: RouterDraft) -> Option<String> {
        let routing = self.routing.clone();
        let saved = async move { routing.save(&id, draft.into()).await };
        match self.done(saved).await {
            Ok(saved) => saved.err(),
            Err(_) => Some(NOT_CONNECTED.to_owned()),
        }
    }

    /// Leaves the service `id`, and forgets its key.
    pub async fn disconnect_router(&self, id: String) {
        let routing = self.routing.clone();
        let left = async move { routing.disconnect(id).await };
        // It is done all the same.
        let _ = self.done(left).await;
    }
}

#[uniffi::export]
impl RouterServicesUpdates {
    /// Nothing until they were read once.
    pub fn now(&self) -> Option<RouterSettings> {
        let routers = self.services.routers();
        let routers = routers.borrow();
        routers.as_deref().map(Into::into)
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut routers = self.routers.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = routers.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits, or will.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}
