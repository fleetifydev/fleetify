//! The servers whose tools the agent gets, as the composer shows them.

use std::future::Future;

use fleetify_client::protocol::{Attachment, ToAttach};
use fleetify_viewmodel::remote::attached::{Change, Offer, Shown, APPLIES_NEXT};
use fleetify_viewmodel::remote::run::no_tools;

use super::{Came, Composer, Now};
use crate::settings::providers::ProviderStanding;

/// The servers a session has, and those it could.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerServers {
    pub attached: Vec<ComposerServer>,
    pub others: Vec<ComposerServer>,
    /// What the button says of itself.
    pub title: String,
    /// Why the agent can't have any.
    pub refusal: Option<String>,
    /// A change is being kept.
    pub is_busy: bool,
    /// What became of the last one.
    pub note: Option<ComposerServersNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerServersNote {
    pub says: String,
    pub is_error: bool,
}

/// A server that is attached, or could be.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerServer {
    pub id: String,
    pub name: String,
    /// How freely agents run commands there.
    pub policy: String,
    /// How the connection stands. None for one that is no longer saved.
    pub standing: Option<ProviderStanding>,
    /// The folder there that the tools start in.
    pub folder: Option<String>,
}

impl From<Shown> for ComposerServer {
    fn from(shown: Shown) -> Self {
        Self {
            id: shown.id,
            name: shown.name,
            policy: shown.policy,
            standing: shown.standing.map(Into::into),
            folder: shown.folder,
        }
    }
}

/// What goes on with them.
#[derive(Default)]
pub(super) struct Attaching {
    is_busy: bool,
    last: Option<Result<(), String>>,
}

impl Composer {
    /// Has the composer looked at once more whenever something of the user's
    /// servers changes.
    pub(super) fn servers_change(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut servers = self.links.remote.watch();
        let door = self.now().door.clone();
        async move {
            while servers.changed().await.is_ok() {
                door.knock();
            }
        }
    }
}

impl Now {
    /// What the session has of servers. None where there are none to have, and
    /// for Fleet itself.
    fn offer(&self) -> Option<Offer> {
        if self.links.map.is_some() {
            return None;
        }
        let session = self.session()?;
        let runs_on = session.remote_connection_id.as_deref();
        let runs_on = runs_on.filter(|_| session.exec_mode == "ssh");
        let known = self.links.remote.watch();
        let known = known.borrow();
        let offer = match &self.links.draft {
            Some(draft) => Offer::of_draft(&draft.attached(), &known.servers, runs_on),
            None => Offer::of_session(&self.servers, &known.servers, runs_on),
        };
        (!known.servers.all().is_empty() || !offer.attached.is_empty()).then_some(offer)
    }

    pub(super) fn shown_servers(&self) -> Option<ComposerServers> {
        let offer = self.offer()?;
        let session = self.session()?;
        let refusal = no_tools(&session.tool, &session.exec_mode, self.choices.lineup());
        let last = self.attaching.last.as_ref();
        Some(ComposerServers {
            title: offer.title(),
            attached: offer.attached.into_iter().map(Into::into).collect(),
            others: offer.others.into_iter().map(Into::into).collect(),
            refusal,
            is_busy: self.attaching.is_busy,
            note: last.map(|last| match last {
                Ok(()) => ComposerServersNote {
                    says: APPLIES_NEXT.to_owned(),
                    is_error: false,
                },
                Err(why) => ComposerServersNote {
                    says: why.clone(),
                    is_error: true,
                },
            }),
        })
    }

    fn change_servers(&mut self, change: Change) {
        if self.attaching.is_busy {
            return;
        }
        if let Some(draft) = &self.links.draft {
            draft.change_attached(change);
            self.attaching.last = Some(Ok(()));
            return;
        }
        self.attaching.last = None;
        self.attaching.is_busy = true;
        let (remote, door) = (self.links.remote.clone(), self.door.clone());
        let id = self.links.chat.session_id().to_owned();
        self.links.runtime.spawn(async move {
            door.leave(Came::Attached(remote.attach(&id, change).await));
        });
    }

    pub(super) fn attached(&mut self, kept: Result<Vec<Attachment>, String>) {
        self.attaching.is_busy = false;
        self.attaching.last = Some(kept.map(|servers| {
            let id = self.links.chat.session_id();
            self.links.chats.set_servers(id, servers.clone());
            // Its chat names their tools by them.
            self.links.servers.send_replace(servers.clone());
            self.servers = servers;
        }));
    }
}

#[uniffi::export]
impl Composer {
    /// Gives the agent the tools of the server `id` too, from the next message
    /// on.
    pub fn attach_server(&self, id: &str) {
        let mut now = self.now();
        let change = now.offer().and_then(|offer| offer.attach(id));
        if let Some(change) = change {
            now.change_servers(change);
        }
    }

    /// As [`attach_server`](Self::attach_server), from `folder` there.
    pub fn attach_server_in(&self, id: String, folder: String) {
        self.now().change_servers(Change::Attach(ToAttach {
            connection_id: id,
            workdir: Some(folder),
        }));
    }

    /// Takes the tools of the server `id` away again.
    pub fn detach_server(&self, id: &str) {
        self.now().change_servers(Change::Detach(id.to_owned()));
    }
}
