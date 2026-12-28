//! The servers whose tools a session's agent gets, as the composer shows them
//! (`remote/servers-chip.tsx`).

use fleetify_client::protocol::{Attachment, Server, ServerPolicy, ToAttach};

use super::words::POLICIES;
use super::{standing, Servers};
use crate::settings::providers::Standing;

/// What is said once a change is kept.
pub const APPLIES_NEXT: &str = "Applies from your next message.";

/// A server that is attached, or could be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub id: String,
    pub name: String,
    /// How freely agents run commands there.
    pub policy: String,
    /// How the connection stands. None for a server that is no longer saved.
    pub standing: Option<Standing>,
    /// The folder there that the tools start in.
    pub folder: Option<String>,
}

impl Shown {
    fn of(server: &Server, folder: Option<String>) -> Self {
        Self {
            id: server.id.clone(),
            name: server.setup.name.clone(),
            policy: policy(server.setup.policy),
            standing: Some(standing(&server.state)),
            folder,
        }
    }
}

fn policy(policy: ServerPolicy) -> String {
    let mut all = POLICIES.iter();
    let named = all.find(|(id, _)| *id == policy);
    named.map_or_else(String::new, |(_, name)| name.to_lowercase())
}

/// What a session has, and what else it could.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    pub attached: Vec<Shown>,
    pub others: Vec<Shown>,
}

impl Offer {
    /// Of a session that isn't started yet and `had` these picked. It runs on
    /// the server `runs_on`, if it does on one.
    pub fn of_draft(had: &[ToAttach], servers: &Servers, runs_on: Option<&str>) -> Self {
        let attached = had.iter().filter_map(|had| {
            let server = servers.get(&had.connection_id)?;
            Some(Shown::of(server, had.workdir.clone()))
        });
        Self::with(attached.collect(), servers, runs_on)
    }

    /// Of a session that has `saved`.
    pub fn of_session(saved: &[Attachment], servers: &Servers, runs_on: Option<&str>) -> Self {
        let attached = saved.iter().map(|saved| {
            let (own, folder) = (&saved.server, saved.workdir.clone());
            match servers.get(&own.connection_id) {
                Some(server) => Shown::of(server, folder),
                None => Shown {
                    id: own.connection_id.clone(),
                    name: own.name.clone(),
                    policy: match &*own.policy {
                        "read_only" => policy(ServerPolicy::ReadOnly),
                        "ask" => policy(ServerPolicy::Ask),
                        "full" => policy(ServerPolicy::Full),
                        other => other.to_owned(),
                    },
                    standing: None,
                    folder,
                },
            }
        });
        Self::with(attached.collect(), servers, runs_on)
    }

    fn with(attached: Vec<Shown>, servers: &Servers, runs_on: Option<&str>) -> Self {
        let is_free = |server: &&Server| {
            runs_on != Some(&*server.id) && attached.iter().all(|had| had.id != server.id)
        };
        let others = servers.all().iter().filter(is_free);
        let others = others
            .map(|server| Shown::of(server, server.setup.default_path.clone()))
            .collect();
        Self { attached, others }
    }

    /// What the button says of itself.
    pub fn title(&self) -> String {
        if self.attached.is_empty() {
            return "Servers".to_owned();
        }
        let names: Vec<_> = self.attached.iter().map(|had| &*had.name).collect();
        names.join(", ")
    }

    /// Attaches the server `id` too, if it isn't yet.
    pub fn attach(&self, id: &str) -> Option<Change> {
        let new = self.others.iter().find(|other| other.id == id)?;
        Some(Change::Attach(ToAttach {
            connection_id: new.id.clone(),
            workdir: new.folder.clone(),
        }))
    }
}

/// A change to the servers of a session, which may have others than the app
/// knows of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Attach(ToAttach),
    /// Takes away the one with this ID.
    Detach(String),
}

impl Change {
    /// What a session has then that `had` these.
    pub fn of(self, mut had: Vec<ToAttach>) -> Vec<ToAttach> {
        let id = match &self {
            Self::Attach(new) => &new.connection_id,
            Self::Detach(id) => id,
        };
        had.retain(|own| own.connection_id != *id);
        if let Self::Attach(new) = self {
            had.push(new);
        }
        had
    }
}
