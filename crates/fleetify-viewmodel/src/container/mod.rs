//! A container for a new session: one that runs, or one that Fleetify starts
//! (`chat/docker-container-panel.tsx`, `lib/…-target.ts`).

use fleetify_client::protocol::{
    ContainerFolder, ContainerRecipe, ContainerSource, DockerContainer, DockerImage, DockerStatus,
};

/// What the folder of a session in a container starts with: the container's ID
/// and the folder there follow.
pub(crate) const IN_A_CONTAINER: &str = "docker://";
/// How many images are offered at once.
const MOST_IMAGES: usize = 8;

/// How Docker is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Docker {
    #[default]
    Checking,
    /// Its command isn't there.
    Missing,
    /// Its daemon doesn't answer, for this reason.
    Down(String),
    Ready,
}

impl From<DockerStatus> for Docker {
    fn from(status: DockerStatus) -> Self {
        if !status.installed {
            Self::Missing
        } else if status.running {
            Self::Ready
        } else {
            let why = status.error.filter(|why| !why.is_empty());
            Self::Down(why.unwrap_or_else(|| "Daemon is not running".to_owned()))
        }
    }
}

/// The folders of a container that the user looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub container: String,
    pub folder: ContainerFolder,
    pub is_reading: bool,
    pub failed: Option<String>,
    /// Whether the agent's program is in it, once that is known.
    pub has_agent: Option<bool>,
}

impl Opened {
    pub fn new(container: &str) -> Self {
        Self {
            container: container.to_owned(),
            folder: ContainerFolder {
                path: "/".to_owned(),
                entries: Vec::new(),
            },
            is_reading: true,
            failed: None,
            has_agent: None,
        }
    }

    /// The folder above the one that shows, if there is one.
    pub fn above(&self) -> Option<String> {
        let path = self.folder.path.trim_end_matches('/');
        let cut = path.rfind('/')?;
        Some(match &path[..cut] {
            "" => "/".to_owned(),
            above => above.to_owned(),
        })
    }

    /// The folder `name` in the one that shows.
    pub fn inside(&self, name: &str) -> String {
        format!("{}/{name}", self.folder.path.trim_end_matches('/'))
    }
}

/// What is known of Docker and its containers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Containers {
    pub docker: Docker,
    pub all: Vec<DockerContainer>,
    /// They were read, or couldn't be.
    pub is_known: bool,
    pub is_reading: bool,
    /// Why they couldn't be read.
    pub failed: Option<String>,
    pub images: Vec<DockerImage>,
    pub opened: Option<Opened>,
}

impl Containers {
    /// Those that run, once that is known.
    pub fn known(&self) -> Option<&[DockerContainer]> {
        self.is_known.then_some(&*self.all)
    }
}

/// The program of the agent `tool`, as it is called in a container.
pub fn program(tool: &str) -> &str {
    match tool {
        "claude-code" => "claude",
        "codex-cli" => "codex",
        "kimi-code" => "kimi",
        "grok-build" => "grok",
        "github-copilot" => "copilot",
        "hermes-agent" => "hermes",
        tool => tool,
    }
}

/// Why the agent `tool` can't run in a container, if it can't.
pub fn refusal(tool: &str) -> Option<&'static str> {
    match tool {
        "antigravity-cli" => Some(
            "Antigravity CLI needs a terminal and writes its config next to the agent, so it \
             can't run in a container yet.",
        ),
        "antigravity-sdk" => Some(
            "The Antigravity SDK agent runs a host Python SDK that provisions its own remote \
             sandbox.",
        ),
        _ => None,
    }
}

/// Whether `container` is the one that a session knows as `id`, which can be a
/// short ID, a whole one, or a name.
pub fn is_it(container: &DockerContainer, id: &str) -> bool {
    let own = &*container.id;
    container.name == id
        || !own.is_empty() && !id.is_empty() && (id.starts_with(own) || own.starts_with(id))
}

/// The container that the folder of a session names.
pub fn of_folder(folder: &str) -> Option<&str> {
    let rest = folder.strip_prefix(IN_A_CONTAINER)?;
    let id = rest.split('/').next().unwrap_or_default();
    (!id.is_empty()).then_some(id)
}

/// What a folder in a container is called.
pub(crate) fn name_of(folder: &str) -> Option<String> {
    let id = of_folder(folder)?;
    let path = folder.strip_prefix(IN_A_CONTAINER)?.strip_prefix(id)?;
    let last = path.split('/').rfind(|part| !part.is_empty());
    let name = last.map_or_else(|| id.chars().take(12).collect(), str::to_owned);
    Some(name)
}

/// How a session's container stands, as the chip over the composer says it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "ContainerChip")
)]
pub struct Chip {
    pub name: String,
    pub title: String,
    /// Whether it runs. None while that isn't known, or before it is started.
    pub runs: Option<bool>,
}

/// The chip of a session that is attached to the container `id`, or gets one
/// made as `recipe` says. `all` are those that run, once that is known.
pub fn chip(
    id: Option<&str>,
    recipe: Option<&ContainerRecipe>,
    all: Option<&[DockerContainer]>,
) -> Option<Chip> {
    if id.is_none() && recipe.is_none() {
        return None;
    }
    let found = id.and_then(|id| all?.iter().find(|own| is_it(own, id)));
    let image = recipe.and_then(|recipe| recipe.image.clone());
    let name = match (found, id) {
        (Some(found), _) if !found.name.is_empty() => found.name.clone(),
        (_, Some(id)) => id.chars().take(12).collect(),
        _ => image.unwrap_or_else(|| "container".to_owned()),
    };
    let runs = id.and(all).map(|_| found.is_some());
    let mut title = match (id, runs) {
        (None, _) => "Starts when you send the first message. Click to change the container setup."
            .to_owned(),
        (_, Some(false)) => {
            format!("Container '{name}' isn't running — start it, or switch back to this machine.")
        }
        _ => format!("Running inside your container '{name}'. Fleetify never stops it."),
    };
    if recipe.is_some_and(|recipe| recipe.copies_sign_in) {
        title.push_str(" A copy of your sign-in is inside it.");
    }
    Some(Chip { name, title, runs })
}

/// What the user fills in to have a container started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    pub source: ContainerSource,
    pub image: String,
    /// The picked Dockerfile or compose file. Empty for the usual one.
    pub file: String,
    pub service: String,
    /// The agent whose sign-in goes into it as a copy, if the user agreed to
    /// one's.
    copies_for: Option<String>,
}

impl Form {
    pub fn pick(&mut self, source: ContainerSource) {
        self.source = source;
        self.file.clear();
    }

    /// Goes on with a compose file that was written for the image.
    pub fn take_compose(&mut self, file: String, service: String) {
        self.source = ContainerSource::Compose;
        self.file = file;
        self.service = service;
    }

    /// What is missing, where the session has a folder on this computer or not.
    pub fn blocker(&self, has_folder: bool) -> Option<&'static str> {
        match self.source {
            ContainerSource::Compose if !has_folder => Some("Choose a compose file first."),
            _ if !has_folder => Some("Pick a folder or repo first."),
            ContainerSource::Image if self.image.trim().is_empty() => Some("Enter an image."),
            _ => None,
        }
    }

    /// What the button says that takes it.
    pub fn takes(&self) -> &'static str {
        match self.source {
            ContainerSource::Image => "Run in this image",
            ContainerSource::Dockerfile => "Build & run",
            ContainerSource::Compose => "Start the stack",
        }
    }

    /// Whether a copy of the agent `tool`'s sign-in goes into it.
    pub fn copies_sign_in(&self, tool: &str) -> bool {
        self.copies_for.as_deref() == Some(tool)
    }

    pub fn copy_sign_in(&mut self, tool: &str, yes: bool) {
        self.copies_for = yes.then(|| tool.to_owned());
    }

    /// The container for the agent `tool`.
    pub fn recipe(&self, tool: &str) -> ContainerRecipe {
        let some = |text: &str, of: bool| {
            let text = text.trim();
            (of && !text.is_empty()).then(|| text.to_owned())
        };
        let is = |source| self.source == source;
        ContainerRecipe {
            source: self.source,
            image: some(&self.image, is(ContainerSource::Image)),
            file: some(&self.file, !is(ContainerSource::Image)),
            service: some(&self.service, is(ContainerSource::Compose)),
            copies_sign_in: self.copies_sign_in(tool) && !is(ContainerSource::Compose),
        }
    }
}

/// The images to offer for what is `typed`: none once it is the only one.
pub fn offered<'a>(images: &'a [DockerImage], typed: &str) -> Vec<&'a DockerImage> {
    let typed = typed.trim();
    let words = typed.to_lowercase();
    let is_like = |image: &&DockerImage| image.name.to_lowercase().contains(&words);
    let found: Vec<_> = images.iter().filter(is_like).take(MOST_IMAGES).collect();
    match &*found {
        [only] if only.name == typed => Vec::new(),
        _ => found,
    }
}

/// A Dockerfile or a compose file that was picked: the folder that the session
/// works in from now on, if that changes, and what the file is called there.
pub fn picked_file(
    file: &str,
    source: ContainerSource,
    folder: Option<&str>,
) -> (Option<String>, String) {
    let plain = file.replace('\\', "/");
    if let Some(folder) = folder {
        if let Some(inside) = within(&plain, folder) {
            return (None, inside);
        }
        // A Dockerfile may lie elsewhere; a compose file's folder is the
        // project's.
        if source != ContainerSource::Compose {
            return (None, file.to_owned());
        }
    }
    match plain.rsplit_once('/') {
        Some((above, name)) if !above.is_empty() => {
            // In the system's own way of writing it.
            (Some(file[..above.len()].to_owned()), name.to_owned())
        }
        _ => (None, plain),
    }
}

/// `file` as it is called in `folder`, if it is in there.
fn within(file: &str, folder: &str) -> Option<String> {
    let folder = folder.replace('\\', "/");
    let folder = folder.trim_end_matches('/');
    let (start, rest) = (file.get(..folder.len())?, file.get(folder.len()..)?);
    let is_windows = file.as_bytes().get(1) == Some(&b':') || file.starts_with("//");
    let is_same = if is_windows {
        start.eq_ignore_ascii_case(folder)
    } else {
        start == folder
    };
    let inside = rest.strip_prefix('/')?;
    is_same.then(|| inside.to_owned())
}
