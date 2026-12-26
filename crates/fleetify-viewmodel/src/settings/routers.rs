//! The services that pick the model for a task, and those that carry calls to
//! the providers (`settings/routers-section.tsx`, `routers/router-card.tsx`).

use serde::Deserialize;
use serde_json::{json, Value};

/// The router that is always there.
pub const BUILTIN: &str = "builtin";
/// No gateway: calls go straight to the providers.
pub const DIRECT: &str = "none-proxy";

/// What a service can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Picks the agent and the model for a task.
    Decision,
    /// Carries the calls to the providers.
    Proxy,
}

impl Role {
    pub const ALL: [Self; 2] = [Self::Decision, Self::Proxy];

    /// What the settings are saved under.
    pub fn id(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Proxy => "proxy",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Decision => "Router",
            Self::Proxy => "Gateway",
        }
    }

    /// What it does. Where it `is_alone`, only what is built in can.
    pub fn about(self, is_alone: bool) -> String {
        let about = match self {
            Self::Decision => "Picks the agent and model for Fleet's tasks and Auto turns.",
            Self::Proxy => "Carries your API providers' calls. A CLI agent calls its own service.",
        };
        let more = if is_alone {
            " Connect a service below to pick it here."
        } else {
            ""
        };
        format!("{about}{more}")
    }
}

/// What is said of smart routing beside its switch.
pub fn about_routing(is_on: bool) -> &'static str {
    if is_on {
        "Your router picks the agent and model for Fleet's tasks."
    } else {
        "Off: each session runs on the agent you pick. You can still set routers up below."
    }
}

/// Where a service runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// At the address it is known by.
    Managed,
    /// At one of the user's.
    SelfHosted,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Managed => "API",
            Self::SelfHosted => "Local",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Managed => "managed",
            Self::SelfHosted => "self_hosted",
        }
    }
}

/// How a service stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    BuiltIn,
    Connected,
    NeedsSetup,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Service {
    pub id: String,
    #[serde(rename = "display_name")]
    pub name: String,
    #[serde(rename = "capabilities")]
    pub roles: Vec<Role>,
    /// How it can be connected. None for one that needs nothing.
    pub modes: Vec<Mode>,
    pub connected: bool,
    active_for_decision: bool,
    active_for_proxy: bool,
    #[serde(default)]
    metadata: Value,
}

impl Service {
    pub fn can(&self, role: Role) -> bool {
        self.roles.contains(&role)
    }

    pub fn is_used_as(&self, role: Role) -> bool {
        match role {
            Role::Decision => self.active_for_decision,
            Role::Proxy => self.active_for_proxy,
        }
    }

    /// Whether it can't be connected or left: it is part of the app.
    pub fn is_built_in(&self) -> bool {
        matches!(&*self.id, BUILTIN | DIRECT)
    }

    /// Nothing for one that can't be connected.
    pub fn standing(&self) -> Option<Standing> {
        if self.is_built_in() {
            Some(Standing::BuiltIn)
        } else if self.connected {
            Some(Standing::Connected)
        } else {
            (!self.modes.is_empty()).then_some(Standing::NeedsSetup)
        }
    }

    /// The address that was saved for it, or nothing.
    pub fn base_url(&self) -> &str {
        self.metadata["base_url"].as_str().unwrap_or_default()
    }

    /// How it is connected, or would be at first.
    pub fn mode(&self) -> Mode {
        if !self.base_url().is_empty() && self.modes.contains(&Mode::SelfHosted) {
            return Mode::SelfHosted;
        }
        self.modes.first().copied().unwrap_or(Mode::Managed)
    }

    pub fn about(&self) -> About {
        about(&self.id)
    }

    /// What connecting it as `mode` says takes.
    pub fn about_mode(&self, mode: Mode) -> String {
        match (mode, self.about().hosted_at) {
            (Mode::Managed, Some(at)) => {
                format!("Uses the hosted API at {at}. Provide your API key below.")
            }
            (Mode::Managed, None) => "Uses the hosted API. Provide your API key below.".to_owned(),
            (Mode::SelfHosted, _) => {
                "Self-hosted deployment. Provide the base URL of your instance + an API key."
                    .to_owned()
            }
        }
    }

    /// What the empty field for the address of the user's own shows.
    pub fn example_url(&self) -> &'static str {
        match &*self.id {
            "litellm" => "http://localhost:4000",
            _ => "https://router.your-domain.example",
        }
    }

    /// Its name where there is little room.
    pub fn short_name(&self) -> &str {
        self.about().short_name.unwrap_or(&self.name)
    }

    /// What it decides with, if that can be set.
    pub fn routing_model(&self) -> Option<RoutingModel> {
        let model = routing_model(&self.id);
        model.filter(|_| self.can(Role::Decision))
    }
}

/// All services, and whether tasks are routed.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Routers {
    #[serde(rename = "tiles")]
    pub services: Vec<Service>,
    pub enabled: bool,
}

impl Routers {
    /// Those to pick from for a role: the one that is always there, and those
    /// that are connected.
    pub fn choices(&self, role: Role) -> impl Iterator<Item = &Service> {
        let services = self.services.iter();
        services.filter(move |it| it.can(role) && (it.is_built_in() || it.connected))
    }

    /// Those with a row of their own. Calling the providers directly is no
    /// service.
    pub fn listed(&self) -> impl Iterator<Item = &Service> {
        self.services.iter().filter(|it| it.id != DIRECT)
    }

    /// What `service` is put to use as once it is connected for the first
    /// time, where only what is built in does that now. One that can do both
    /// is never made the gateway unasked: calls would go through it.
    pub fn first_use(&self, service: &Service) -> Option<Role> {
        let is_free = |role, id: &str| {
            let mut services = self.services.iter();
            services.any(|it| it.id == id && it.is_used_as(role))
        };
        if service.can(Role::Decision) {
            return is_free(Role::Decision, BUILTIN).then_some(Role::Decision);
        }
        let is_gateway = service.can(Role::Proxy) && is_free(Role::Proxy, DIRECT);
        is_gateway.then_some(Role::Proxy)
    }
}

/// What is said of a service.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct About {
    short_name: Option<&'static str>,
    /// In a line, on its row.
    pub summary: &'static str,
    /// In full, over its form.
    pub text: &'static str,
    /// The page with its keys.
    pub keys_page: Option<&'static str>,
    /// Where it runs unless the user runs it.
    pub hosted_at: Option<&'static str>,
}

fn about(id: &str) -> About {
    match id {
        BUILTIN => About {
            short_name: Some("Built-in"),
            summary: "Picks by task size, price and how your agents did.",
            ..About::default()
        },
        DIRECT => About {
            short_name: Some("Direct"),
            ..About::default()
        },
        "notdiamond" => About {
            summary: "Picks the model for each prompt.",
            text: "Not Diamond's model router recommends a model for each prompt, among the ones \
                   you can run. Built for autonomous coding agents.",
            keys_page: Some("https://app.notdiamond.ai/api-keys"),
            hosted_at: Some("https://api.notdiamond.ai"),
            ..About::default()
        },
        "openrouter" => About {
            summary: "Auto Code picks the model; one key for every provider.",
            text: "As the router, OpenRouter's Auto Router picks the model for each task. Fleet \
                   runs the pick on your own provider of that model when you have one (Claude Code \
                   for a Claude model), and through OpenRouter otherwise. As the gateway, your API \
                   providers' calls go through OpenRouter.",
            keys_page: Some("https://openrouter.ai/settings/keys"),
            hosted_at: Some("https://openrouter.ai/api/v1"),
            ..About::default()
        },
        "requesty" => About {
            summary: "Your routing policy picks the model.",
            text: "As the router, your Requesty routing policy picks the model for each task, and \
                   Fleet runs it on your own provider of that model. As the gateway, your API \
                   providers' calls go through Requesty, with its fallbacks and spend limits.",
            keys_page: Some("https://app.requesty.ai/api-keys"),
            hosted_at: Some("https://router.requesty.ai/v1"),
            ..About::default()
        },
        "weave" => About {
            short_name: Some("Weave"),
            summary: "Routing for each request, built for coding agents.",
            text: "Weave Router picks the model for each request. As the gateway, your API \
                   providers' calls go through it. One key works for both.",
            keys_page: Some("https://router.workweave.ai/dashboard"),
            hosted_at: Some("https://router.workweave.ai"),
        },
        "litellm" => About {
            summary: "Your own proxy, with its auto router.",
            text: "Self-hosted: point Fleet at your LiteLLM proxy. As the router, it asks your \
                   proxy's auto router which model fits each task. As the gateway, your API \
                   providers' calls go through the proxy, with its fallbacks and budgets.",
            keys_page: Some("https://docs.litellm.ai/docs/proxy/quick_start"),
            ..About::default()
        },
        "portkey" => About {
            summary: "Logs, caching, guardrails and budgets.",
            text: "An enterprise gateway: your API providers' calls go through Portkey with your \
                   own provider keys.",
            keys_page: Some("https://app.portkey.ai/api-keys"),
            hosted_at: Some("https://api.portkey.ai/v1"),
            ..About::default()
        },
        "vercel" => About {
            short_name: Some("Vercel"),
            summary: "One key for every provider, with failover.",
            text:
                "Vercel's AI Gateway: your API providers' calls go through it, with failover and \
                   usage in your Vercel dashboard.",
            keys_page: Some("https://vercel.com/docs/ai-gateway"),
            hosted_at: Some("https://ai-gateway.vercel.sh/v1"),
        },
        "cloudflare" => About {
            short_name: Some("Cloudflare"),
            summary: "Logs, caching and rate limits in your Cloudflare account.",
            text: "Cloudflare AI Gateway in front of your providers. Enter your gateway URL \
                   (https://gateway.ai.cloudflare.com/v1/<account>/<gateway>) and, for an \
                   authenticated gateway, its token.",
            keys_page: Some("https://developers.cloudflare.com/ai-gateway/"),
            ..About::default()
        },
        _ => About::default(),
    }
}

/// The model a router decides with, which the user names or picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutingModel {
    pub name: &'static str,
    /// What the empty field shows.
    pub example: &'static str,
    /// What is said under the field.
    pub text: &'static str,
    is_required: bool,
    /// Those to pick from, the usual one first. None where it is typed.
    offered: &'static [(&'static str, &'static str, &'static str)],
}

/// A model to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// What is said of it once it is picked.
    pub text: &'static str,
}

fn routing_model(id: &str) -> Option<RoutingModel> {
    let model = match id {
        "requesty" => RoutingModel {
            name: "Routing policy",
            example: "policy/my-auto-policy",
            text: "Requesty routes by a policy you create at app.requesty.ai/routing-policies; \
                   enter it as policy/<name>.",
            is_required: true,
            offered: &[],
        },
        "litellm" => RoutingModel {
            name: "Auto router model",
            example: "auto_router",
            text: "The model name your proxy's auto router has in its config.",
            is_required: false,
            offered: &[],
        },
        "openrouter" => RoutingModel {
            name: "Router",
            example: "",
            text: "",
            is_required: false,
            offered: &[
                (
                    "openrouter/auto-code",
                    "Auto Code",
                    "OpenRouter's router for coding agents: the work Fleet gives out.",
                ),
                (
                    "openrouter/auto",
                    "Auto",
                    "OpenRouter's router for mixed work.",
                ),
            ],
        },
        _ => return None,
    };
    Some(model)
}

impl RoutingModel {
    /// Whether it is picked, not typed.
    pub fn is_picked(&self) -> bool {
        !self.offered.is_empty()
    }

    /// The one in use when `saved` is what was saved.
    pub fn in_use(&self, saved: Option<&str>) -> String {
        let usual = self.offered.first().map(|(id, ..)| *id);
        let saved = saved.filter(|saved| !saved.is_empty());
        saved.or(usual).unwrap_or_default().to_owned()
    }

    /// Those to pick from. One that was saved and isn't offered stays one.
    pub fn choices(&self, saved: &str) -> Vec<Choice> {
        let offered = self.offered.iter();
        let mut choices: Vec<_> = offered
            .map(|&(id, name, text)| Choice {
                id: id.to_owned(),
                name: name.to_owned(),
                text,
            })
            .collect();
        if !saved.is_empty() && choices.iter().all(|choice| choice.id != saved) {
            choices.push(Choice {
                id: saved.to_owned(),
                name: saved.to_owned(),
                text: "The router saved before.",
            });
        }
        choices
    }
}

/// What the form of a service has in it.
#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    pub mode: Mode,
    pub key: String,
    pub base_url: String,
    pub model: String,
    /// The model that was saved, once that is known.
    pub saved_model: Option<String>,
}

/// What saving a form comes to.
#[derive(Debug, Clone, PartialEq)]
pub enum Saving {
    /// Something is missing.
    Refused(String),
    /// The saved key never comes back here, so it has to be typed again.
    NeedsKey(&'static str),
    /// It is as it was saved.
    Nothing,
    /// Only the model it decides with is another.
    Model,
    /// Its key is new. This is saved with it.
    Connect(Value),
}

impl Draft {
    pub fn saving(&self, service: &Service) -> Saving {
        let refused = |why: &str| Saving::Refused(why.to_owned());
        let has_key = !self.key.is_empty();
        if !has_key && !service.connected {
            return refused("API key is required");
        }
        let is_own = self.mode == Mode::SelfHosted;
        if is_own && self.base_url.is_empty() {
            return refused("Base URL is required for self-hosted mode");
        }
        let model = service.routing_model();
        if let Some(model) = model.filter(|it| it.is_required && self.model.is_empty()) {
            return Saving::Refused(format!("{} is required: {}", model.name, model.text));
        }
        if !has_key {
            let is_moved =
                self.mode != service.mode() || is_own && self.base_url != service.base_url();
            return if is_moved {
                Saving::NeedsKey("Enter your API key to confirm the change.")
            } else if model.is_some() && self.model != self.saved_model.as_deref().unwrap_or("") {
                Saving::Model
            } else {
                Saving::Nothing
            };
        }
        let mut details = json!({ "mode": self.mode.id() });
        if is_own {
            details["base_url"] = json!(self.base_url);
        }
        Saving::Connect(details)
    }

    /// The model that is saved with it, if one is. An empty one takes the
    /// saved one's place only if that was seen.
    pub fn new_model(&self, service: &Service) -> Option<&str> {
        let is_known = self.saved_model.is_some() || !self.model.is_empty();
        let has_one = service.routing_model().is_some();
        (is_known && has_one).then_some(&*self.model)
    }
}
