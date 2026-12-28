//! A folder on a server, picked for a session that isn't started yet: for its
//! agent to run there, or to use the server's tools.

use std::sync::Arc;

use fleetify_client::protocol::{self, EntryKind, Server, ServerPlace, ServerState, ToAttach};
use fleetify_host::remote_servers::RemoteServers;
use fleetify_host::server_folders::ServerFolders;
use fleetify_viewmodel::draft::Source;
use fleetify_viewmodel::remote::attached::Change;
use fleetify_viewmodel::remote::folders::{above, inside, trail, Browsing, Doing};
use fleetify_viewmodel::remote::{destination, retry_note, run, standing};

use super::state::DraftPicked;
use super::{Drafting, SessionDraft};
use crate::settings::providers::ProviderStanding;
use crate::settings::remote::ServerMode;

/// What the menu shows of the servers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RemotePlaces {
    Loading,
    /// They couldn't be read, and this is why.
    Failed {
        why: String,
    },
    /// The servers, by name. None are saved where there are none.
    Servers {
        servers: Vec<RemoteChoice>,
    },
    /// The folders of one.
    On {
        server: RemoteChoice,
        folder: Box<RemoteFolder>,
    },
}

/// A server to pick a folder on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteChoice {
    pub id: String,
    pub name: String,
    /// Where it is.
    pub place: String,
    pub standing: ProviderStanding,
    /// What is said under an error that the app deals with by itself.
    pub note: Option<String>,
    /// The question of ssh's that it waits for.
    pub question: Option<String>,
}

/// What of a server's folders shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteFolder {
    pub doing: RemoteDoing,
    /// The folder that shows, if one was read.
    pub listing: Option<RemoteListing>,
    /// What the folder is picked for.
    pub mode: ServerMode,
    /// Why the session can't have one for that.
    pub refusal: Option<String>,
    pub can_pick: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RemoteDoing {
    Nothing,
    Connecting,
    Reading,
    Failed { why: String },
}

/// A folder on a server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteListing {
    pub path: String,
    /// The way to it, itself last.
    pub trail: Vec<RemoteCrumb>,
    /// There is a folder above it.
    pub has_above: bool,
    pub entries: Vec<RemoteEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteCrumb {
    pub name: String,
    /// The whole path, where the name doesn't say it.
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteEntry {
    pub name: String,
    pub is_folder: bool,
}

impl From<&Server> for RemoteChoice {
    fn from(server: &Server) -> Self {
        Self {
            id: server.id.clone(),
            name: server.setup.name.clone(),
            place: destination(&server.setup),
            standing: standing(&server.state).into(),
            note: retry_note(&server.state).map(str::to_owned),
            question: match &server.state {
                ServerState::NeedsYou { prompt_id } => Some(prompt_id.clone()),
                _ => None,
            },
        }
    }
}

fn listing(now: &Browsing, server: &Server) -> Option<RemoteListing> {
    let folder = now.folder.as_ref()?;
    let trail = trail(folder, home(server)).into_iter();
    let entries = folder.entries.iter();
    Some(RemoteListing {
        path: folder.path.clone(),
        trail: trail
            .map(|crumb| RemoteCrumb {
                name: crumb.name,
                title: crumb.title,
            })
            .collect(),
        has_above: above(folder).is_some(),
        entries: entries
            .map(|entry| RemoteEntry {
                name: entry.name.clone(),
                is_folder: entry.kind == EntryKind::Folder,
            })
            .collect(),
    })
}

fn home(server: &Server) -> Option<&str> {
    let probe = server.probe.as_ref()?;
    Some(&*probe.home).filter(|home| !home.is_empty())
}

/// What somebody looks at of the user's servers.
pub(crate) struct Looks<'a> {
    pub servers: &'a RemoteServers,
    pub folders: &'a ServerFolders,
}

impl Looks<'_> {
    /// What is looked at, and the server that it is on.
    fn browsed(&self) -> Option<(Browsing, Server)> {
        let now = self.folders.watch().borrow().clone()?;
        let known = self.servers.watch();
        let server = known.borrow().servers.get(&now.server).cloned()?;
        Some((now, server))
    }

    fn look_into(&self, find: impl FnOnce(&Browsing, &Server) -> Option<ServerPlace>) {
        if let Some((now, server)) = self.browsed() {
            if let Some(at) = find(&now, &server) {
                self.folders.open(&server.id, at);
            }
        }
    }

    /// Opens a part of the way to the folder that shows.
    pub fn open_crumb(&self, nth: usize) {
        self.look_into(|now, server| {
            let trail = trail(now.folder.as_ref()?, home(server));
            trail.into_iter().nth(nth).map(|crumb| crumb.at)
        });
    }

    /// Opens the folder above the one that shows.
    pub fn open_above(&self) {
        self.look_into(|now, _| above(now.folder.as_ref()?));
    }

    /// Opens a folder in the one that shows.
    pub fn open_inside(&self, name: &str) {
        self.look_into(|now, _| Some(inside(now.folder.as_ref()?, name)));
    }

    /// Tries again what failed.
    pub fn open_again(&self) {
        self.look_into(|now, _| match &now.doing {
            Doing::Failed { at, .. } => Some(at.clone()),
            _ => None,
        });
    }

    /// What shows. `picked_for` says what a folder on a server is picked for, and
    /// why it can't be.
    pub fn places(
        &self,
        picked_for: impl FnOnce(&Server) -> (protocol::ServerMode, Option<String>),
    ) -> RemotePlaces {
        if let Some((now, server)) = self.browsed() {
            let (mode, refusal) = picked_for(&server);
            return RemotePlaces::On {
                folder: Box::new(RemoteFolder {
                    listing: listing(&now, &server),
                    mode: mode.into(),
                    can_pick: refusal.is_none() && now.picks().is_some(),
                    refusal,
                    doing: match now.doing {
                        Doing::Nothing => RemoteDoing::Nothing,
                        Doing::Connecting => RemoteDoing::Connecting,
                        Doing::Reading => RemoteDoing::Reading,
                        Doing::Failed { why, .. } => RemoteDoing::Failed { why },
                    },
                }),
                server: (&server).into(),
            };
        }
        let known = self.servers.watch();
        let known = known.borrow();
        let all = known.servers.all();
        if !all.is_empty() || known.servers.is_listed() {
            return RemotePlaces::Servers {
                servers: all.iter().map(Into::into).collect(),
            };
        }
        match &known.error {
            Some(why) => RemotePlaces::Failed { why: why.clone() },
            None => RemotePlaces::Loading,
        }
    }
}

impl Drafting {
    /// Tells whenever something of the servers changes, or of their folders.
    pub(super) fn follow_servers(self: &Arc<Self>) {
        let mut servers = self.links.servers.watch();
        let mut folders = self.links.folders.watch();
        let own = Arc::downgrade(self);
        self.links.runtime.spawn(async move {
            loop {
                let changed = tokio::select! {
                    changed = servers.changed() => changed,
                    changed = folders.changed() => changed,
                };
                let Some(own) = own.upgrade().filter(|_| changed.is_ok()) else {
                    return;
                };
                if own.now().tab == Source::Remote {
                    own.tell();
                }
            }
        });
    }

    /// Begins with the list of servers, if the menu shows them.
    pub(super) fn read_servers(&self, tab: Source) {
        self.links.folders.leave();
        self.now().server_mode = None;
        if tab == Source::Remote {
            let servers = self.links.servers.clone();
            self.links
                .runtime
                .spawn(async move { servers.read().await });
        }
    }

    /// The servers whose tools its agent gets.
    pub fn attached(&self) -> Vec<ToAttach> {
        self.now().draft.attached().to_vec()
    }

    pub fn change_attached(self: &Arc<Self>, change: Change) {
        self.set(|draft| draft.change_attached(change));
    }

    fn looks(&self) -> Looks<'_> {
        Looks {
            servers: &self.links.servers,
            folders: &self.links.folders,
        }
    }

    /// What a folder on `server` is picked for, and why that can't be.
    fn mode_on(&self, server: &Server) -> (protocol::ServerMode, Option<String>) {
        let now = self.now();
        let said = now.server_mode.as_ref().filter(|(id, _)| *id == server.id);
        let mode = said.map_or(server.setup.default_mode, |(_, mode)| *mode);
        let session = now.draft.session();
        let lineup = self.links.agents.lineup().snapshot();
        let refusal = match mode {
            protocol::ServerMode::Run => run::no_run(&session.tool, &lineup),
            protocol::ServerMode::Attach => {
                run::no_tools(&session.tool, &session.exec_mode, &lineup)
            }
        };
        (mode, refusal)
    }
}

#[uniffi::export]
impl SessionDraft {
    /// What the menu shows of the servers now.
    pub fn remote_places(&self) -> RemotePlaces {
        self.own.looks().places(|server| self.own.mode_on(server))
    }

    /// Shows the folders of a server, which it connects to if need be.
    pub fn open_server(&self, id: &str) {
        self.own.links.folders.open(id, ServerPlace::Usual);
    }

    /// Goes back to the servers.
    pub fn leave_server(&self) {
        self.own.links.folders.leave();
    }

    /// Opens a part of the way to the folder that shows.
    pub fn open_crumb(&self, nth: usize) {
        self.own.looks().open_crumb(nth);
    }

    /// Opens the folder above the one that shows.
    pub fn open_above(&self) {
        self.own.looks().open_above();
    }

    /// Opens a folder in the one that shows.
    pub fn open_inside(&self, name: &str) {
        self.own.looks().open_inside(name);
    }

    /// Tries again what failed.
    pub fn open_again(&self) {
        self.own.looks().open_again();
    }

    /// The folder is picked for this.
    pub fn pick_server_mode(&self, mode: ServerMode) {
        if let Some((_, server)) = self.own.looks().browsed() {
            self.own.now().server_mode = Some((server.id, mode.into()));
        }
    }

    /// Takes the folder that shows. False when that can't be now.
    pub fn pick_server_folder(&self) -> bool {
        let Some((now, server)) = self.own.looks().browsed() else {
            return false;
        };
        let (mode, refusal) = self.own.mode_on(&server);
        let Some(path) = now.picks().filter(|_| refusal.is_none()) else {
            return false;
        };
        match mode {
            protocol::ServerMode::Run => {
                self.own.drop_check();
                self.own.set(|draft| draft.run_on(&server, path));
                self.own.settle();
            }
            protocol::ServerMode::Attach if self.own.moves.is_some() => {
                self.own.now().picked = Some(DraftPicked::Tools {
                    server_id: server.id.clone(),
                    folder: path.to_owned(),
                });
                self.own.tell();
            }
            protocol::ServerMode::Attach => {
                self.own.set(|draft| draft.attach(&server.id, Some(path)));
            }
        }
        true
    }
}
