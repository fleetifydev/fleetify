//! A container for a session that isn't started yet: one of the user's, or one
//! that is started for it.

use std::sync::Arc;

use fleetify_client::protocol::{self, EntryKind};
use fleetify_viewmodel::container::{
    chip, is_it, offered, picked_file, program, refusal, Chip, Containers, Docker, Form,
};
use fleetify_viewmodel::draft::{Draft, Source};
use fleetify_viewmodel::sessions::list::folder_name;
use tokio::task::JoinHandle;

use super::remote::RemoteEntry;
use super::{Drafting, Now, SessionDraft};

/// What the menu shows of containers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ContainerPlaces {
    /// None can be used, and this is why.
    Not {
        title: Option<String>,
        why: String,
    },
    Checking,
    /// Docker doesn't answer, which can be tried again.
    Down {
        why: String,
    },
    Ready {
        shown: Box<ContainerMenu>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContainerMenu {
    /// One is to be started, and none of the user's used.
    pub starts: bool,
    /// How the session leaves the one it has.
    pub leave: Option<ContainerLeave>,
    pub all: Vec<ContainerRow>,
    pub is_reading: bool,
    /// Why they couldn't be read.
    pub failed: Option<String>,
    pub form: ContainerForm,
    /// What the agent's program is called.
    pub program: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContainerLeave {
    pub name: String,
    pub title: String,
}

/// A container of the user's.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContainerRow {
    pub id: String,
    pub name: String,
    pub image: String,
    pub runs: bool,
    /// The session runs in it.
    pub is_attached: bool,
    /// Its folders, while they show.
    pub opened: Option<ContainerBrowser>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContainerBrowser {
    pub path: String,
    pub has_above: bool,
    pub entries: Vec<RemoteEntry>,
    pub is_reading: bool,
    pub failed: Option<String>,
    /// The agent's program isn't in it.
    pub lacks_agent: bool,
}

/// What a container is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContainerSource {
    Image,
    Dockerfile,
    Compose,
}

impl From<protocol::ContainerSource> for ContainerSource {
    fn from(source: protocol::ContainerSource) -> Self {
        match source {
            protocol::ContainerSource::Image => Self::Image,
            protocol::ContainerSource::Dockerfile => Self::Dockerfile,
            protocol::ContainerSource::Compose => Self::Compose,
        }
    }
}

impl From<ContainerSource> for protocol::ContainerSource {
    fn from(source: ContainerSource) -> Self {
        match source {
            ContainerSource::Image => Self::Image,
            ContainerSource::Dockerfile => Self::Dockerfile,
            ContainerSource::Compose => Self::Compose,
        }
    }
}

/// What the user fills in to have one started.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContainerForm {
    pub source: ContainerSource,
    /// The name of the folder that the session works in on this computer.
    pub folder: Option<String>,
    /// The picked Dockerfile or compose file. Empty for the usual one.
    pub file: String,
    pub copies_sign_in: bool,
    /// The agent whose sign-in that is.
    pub agent: String,
    /// The images of this computer that go with what is typed.
    pub images: Vec<ContainerImage>,
    /// A compose file can be written for the image.
    pub offers_compose: bool,
    pub writes_compose: bool,
    /// Why it couldn't be.
    pub not_written: Option<String>,
    /// What the button says, and what is missing before it can be pressed.
    pub takes: String,
    pub blocker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContainerImage {
    pub name: String,
    pub size: String,
}

/// What the user does with containers, besides what Docker says.
#[derive(Default)]
pub(super) struct Starting {
    starts: bool,
    form: Form,
    writes: bool,
    not_written: Option<String>,
    /// Looks whether the session's container still runs.
    looks: Option<Looks>,
}

/// Looks until it is dropped.
struct Looks(JoinHandle<()>);

impl Drop for Looks {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Now {
    fn program(&self) -> &str {
        program(&self.draft.session().tool)
    }

    fn form(&self, docker: &Containers) -> ContainerForm {
        let Starting {
            form,
            writes,
            not_written,
            ..
        } = &self.starting;
        let folder = self.draft.folder_here();
        let tool = &self.draft.session().tool;
        let images = offered(&docker.images, &form.image).into_iter();
        ContainerForm {
            source: form.source.into(),
            folder: folder.map(|folder| folder_name(folder).to_owned()),
            file: form.file.clone(),
            copies_sign_in: form.copies_sign_in(tool),
            agent: tool.clone(),
            images: images
                .map(|image| ContainerImage {
                    name: image.name.clone(),
                    size: image.size.clone(),
                })
                .collect(),
            offers_compose: folder.is_some() && !form.image.trim().is_empty(),
            writes_compose: *writes,
            not_written: not_written.clone(),
            takes: form.takes().to_owned(),
            blocker: form.blocker(folder.is_some()).map(str::to_owned),
        }
    }

    fn containers(&self, docker: &Containers) -> Vec<ContainerRow> {
        let attached = self.draft.container();
        let all = docker.all.iter().map(|own| {
            let opened = docker.opened.as_ref();
            let opened = opened.filter(|opened| opened.container == own.id);
            ContainerRow {
                id: own.id.clone(),
                name: if own.name.is_empty() {
                    own.id.chars().take(12).collect()
                } else {
                    own.name.clone()
                },
                image: own.image.clone(),
                runs: own.state == "running",
                is_attached: attached.is_some_and(|id| is_it(own, id)),
                opened: opened.map(|opened| ContainerBrowser {
                    path: opened.folder.path.clone(),
                    has_above: opened.above().is_some(),
                    entries: opened
                        .folder
                        .entries
                        .iter()
                        .map(|entry| RemoteEntry {
                            name: entry.name.clone(),
                            is_folder: entry.kind == EntryKind::Folder,
                        })
                        .collect(),
                    is_reading: opened.is_reading,
                    failed: opened.failed.clone(),
                    lacks_agent: opened.has_agent == Some(false),
                }),
            }
        });
        all.collect()
    }

    /// The chip of the session's container, if it is to run in one.
    pub(super) fn container_chip(&self, docker: &Containers) -> Option<Chip> {
        chip(self.draft.container(), self.draft.recipe(), docker.known())
    }
}

impl Drafting {
    /// Tells whenever something of Docker changes that shows.
    pub(super) fn follow_docker(self: &Arc<Self>) {
        let mut docker = self.links.docker.watch();
        let own = Arc::downgrade(self);
        self.links.runtime.spawn(async move {
            while docker.changed().await.is_ok() {
                let Some(own) = own.upgrade() else { return };
                own.tell();
            }
        });
    }

    /// Looks at Docker anew, if the menu shows it.
    pub(super) fn read_containers(&self, tab: Source) {
        if tab != Source::Container {
            self.links.docker.close();
            return;
        }
        let mut now = self.now();
        now.starting.starts = now.draft.recipe().is_some();
        now.starting.not_written = None;
        drop(now);
        self.links.docker.check();
    }

    /// Has it looked at whether the container runs that the session is to run
    /// in, for as long as there is one.
    pub(super) fn follow_container(&self, now: &mut Now) {
        let is_inside = now.draft.container().is_some();
        if is_inside != now.starting.looks.is_some() {
            now.starting.looks = is_inside.then(|| {
                let looks = self.links.docker.clone().keep_looking();
                Looks(self.links.runtime.spawn(looks))
            });
        }
    }

    fn change_form(&self, change: impl FnOnce(&mut Starting)) {
        change(&mut self.now().starting);
        self.tell();
    }
}

#[uniffi::export]
impl SessionDraft {
    /// What the menu shows of containers now.
    pub fn container_places(&self) -> ContainerPlaces {
        let docker = self.own.links.docker.watch();
        let docker = docker.borrow().clone();
        let now = self.own.now();
        let draft = &now.draft;
        if draft.server().is_some() {
            let place = draft.place().unwrap_or_default();
            let server = place.split(" · ").next().unwrap_or("a server");
            return ContainerPlaces::Not {
                title: None,
                why: format!(
                    "This session runs on {server}, and containers run on this machine. To use \
                     one, run the session here first from the Local tab."
                ),
            };
        }
        if let Some(why) = refusal(&draft.session().tool) {
            return ContainerPlaces::Not {
                title: Some("This agent can't run in a container".to_owned()),
                why: why.to_owned(),
            };
        }
        match &docker.docker {
            Docker::Checking => ContainerPlaces::Checking,
            Docker::Missing => ContainerPlaces::Not {
                title: Some("Docker isn't installed".to_owned()),
                why: "Install Docker Desktop (or Colima / Rancher Desktop) to use a container as \
                      your workspace."
                    .to_owned(),
            },
            Docker::Down(why) => ContainerPlaces::Down { why: why.clone() },
            Docker::Ready => ContainerPlaces::Ready {
                shown: Box::new(ContainerMenu {
                    starts: now.starting.starts,
                    leave: leave(draft),
                    all: now.containers(&docker),
                    is_reading: docker.is_reading,
                    failed: docker.failed.clone(),
                    form: now.form(&docker),
                    program: now.program().to_owned(),
                }),
            },
        }
    }

    /// Looks for Docker again.
    pub fn check_docker(&self) {
        self.own.links.docker.check();
    }

    /// Reads again which containers run.
    pub fn refresh_containers(&self) {
        self.own.links.docker.read();
    }

    /// Whether one is to be started, or one of the user's used.
    pub fn starts_container(&self, yes: bool) {
        self.own.change_form(|starting| starting.starts = yes);
    }

    /// Shows the folders of a container, or none.
    pub fn open_container(&self, id: Option<String>) {
        match id {
            Some(id) => {
                let program = self.own.now().program().to_owned();
                self.own.links.docker.open(&id, &program);
            }
            None => self.own.links.docker.close(),
        }
    }

    /// Opens the folder `name` in the one that shows, or the one above it.
    pub fn go_in_container(&self, name: Option<String>) {
        let docker = self.own.links.docker.watch();
        let opened = docker.borrow().opened.clone();
        let to = opened.and_then(|opened| match name {
            Some(name) => Some(opened.inside(&name)),
            None => opened.above(),
        });
        if let Some(to) = to {
            self.own.links.docker.go_to(&to);
        }
    }

    /// Has the session run in the folder that shows of the container that is
    /// open. False when that can't be now.
    pub fn use_container(&self) -> bool {
        let docker = self.own.links.docker.watch();
        let opened = docker.borrow().opened.clone();
        let opened = opened.filter(|opened| !opened.is_reading && opened.failed.is_none());
        let Some(opened) = opened else { return false };
        self.own.links.docker.close();
        self.own.drop_check();
        let (id, path) = (&opened.container, &opened.folder.path);
        self.own.set(|draft| draft.attach_container(id, path));
        self.own.settle();
        true
    }

    /// Leaves the container that the session was to run in.
    pub fn leave_container(&self) {
        self.own.set(Draft::leave_container);
    }

    pub fn pick_container_source(&self, source: ContainerSource) {
        self.own
            .change_form(|starting| starting.form.pick(source.into()));
    }

    /// The image and the service of the compose file, as they are typed.
    pub fn type_container(&self, image: String, service: String) {
        self.own.change_form(|starting| {
            starting.form.image = image;
            starting.form.service = service;
        });
    }

    /// Has the usual file used again.
    pub fn clear_container_file(&self) {
        self.own.change_form(|starting| starting.form.file.clear());
    }

    /// Whether a copy of the agent's sign-in goes into it.
    pub fn copy_sign_in(&self, yes: bool) {
        let tool = self.own.now().draft.session().tool.clone();
        self.own
            .change_form(|starting| starting.form.copy_sign_in(&tool, yes));
    }

    /// Takes a folder for the container to have.
    pub fn mount_folder(&self, path: &str) {
        self.own.set(|draft| draft.pick_folder(path));
    }

    /// Takes the Dockerfile or the compose file at `path`. The folder of one can
    /// become the session's.
    pub fn pick_container_file(&self, path: &str) {
        let folder = {
            let mut now = self.own.now();
            let source = now.starting.form.source;
            let (folder, file) = picked_file(path, source, now.draft.folder_here());
            now.starting.form.file = file;
            folder
        };
        if let Some(folder) = folder {
            self.own.set(|draft| draft.pick_folder(&folder));
        }
        self.own.tell();
    }

    /// Writes a compose file that has the image and a container for the agent,
    /// and goes on with that. Returns the service that the agent runs in then.
    pub async fn write_compose_file(&self) -> Option<String> {
        let (folder, image) = {
            let mut now = self.own.now();
            let folder = now.draft.folder_here()?.to_owned();
            if std::mem::replace(&mut now.starting.writes, true) {
                return None;
            }
            now.starting.not_written = None;
            (folder, now.starting.form.image.trim().to_owned())
        };
        self.own.tell();
        let docker = self.own.links.docker.clone();
        let runtime = &self.own.links.runtime;
        let written = runtime
            .spawn(async move { docker.compose_for(&folder, &image).await })
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
        let mut service = None;
        self.own.change_form(|starting| {
            starting.writes = false;
            match written {
                Ok(file) => {
                    service = Some(file.agent_service.clone());
                    starting.form.take_compose(file.file, file.agent_service);
                }
                Err(why) => starting.not_written = Some(why),
            }
        });
        service
    }

    /// Has a container started for the session as the form says. False when
    /// something is missing.
    pub fn start_container(&self) -> bool {
        let recipe = {
            let now = self.own.now();
            let form = &now.starting.form;
            if form.blocker(now.draft.folder_here().is_some()).is_some() {
                return false;
            }
            form.recipe(&now.draft.session().tool)
        };
        self.own.set(|draft| draft.run_in_container(recipe));
        self.own.settle();
        true
    }
}

fn leave(draft: &Draft) -> Option<ContainerLeave> {
    let (name, title) = if draft.container().is_some() {
        (
            "Detach container",
            "Stop using this container — pick a folder to work in instead",
        )
    } else {
        draft.recipe()?;
        ("Run locally", "Run on this machine instead")
    };
    Some(ContainerLeave {
        name: name.to_owned(),
        title: title.to_owned(),
    })
}
