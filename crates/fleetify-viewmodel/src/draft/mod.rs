//! A session that isn't started yet (`openComposer`, `commitComposer` in
//! `stores/app-store.ts`): what it is going to be, until its first message
//! makes it one of the backend's.

pub mod branches;
pub mod history;
pub mod repository;

use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{
    ContainerRecipe, NewPlace, NewSession, RunsAt, Server, Session, SessionChange, ToAttach,
};

use crate::agents::models::{self, Use, ASKED, AUTO};
use crate::agents::{Agent, Lineup};
use crate::chat::Transcript;
use crate::clock;
use crate::container::{self, IN_A_CONTAINER};
use crate::fleet::turn::FLEET_TITLE;
use crate::remote::attached::Change;
use crate::remote::folders::leaf;
use crate::remote::run::capped;
use crate::sessions::list::folder_name;

/// What the draft goes by where a session has its ID.
pub const ID: &str = "__composer__";
/// The same for the session behind Fleet's own chat.
pub const FLEET_ID: &str = "__fleet__";
/// The message that greets in its chat.
pub const WELCOME: &str = "welcome-__composer__";
/// The title of a chat nobody named.
const UNNAMED: &str = "New chat";
/// What the folder of a session on a server starts with: the server's name and
/// the folder there follow.
const ON_A_SERVER: &str = "ssh://";
const USUAL_EFFORT: &str = "high";
/// What Fleet runs on until it is known which agents can be used.
const FLEETS_AGENT: &str = "claude-code";

/// What a new session starts with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Defaults {
    /// The folder to work in.
    pub folder: Option<String>,
    /// The agent and model that every new session is to have.
    pub model: Option<(String, String)>,
    /// How much effort it is to take, along with `model`.
    pub effort: Option<String>,
    /// The agent and model for whoever hasn't used one yet.
    pub first_model: Option<(String, String)>,
}

/// A repository to clone once the session starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub url: String,
    /// The branch to work on, or to start from. Its usual one without it.
    pub branch: Option<String>,
}

/// A repository to clone now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clone {
    pub url: String,
    /// The branch to check out in the clone.
    pub branch: Option<String>,
}

/// Where a session can work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "DraftSource"))]
pub enum Source {
    /// In a folder of this computer's.
    Local,
    /// In a clone of a repository.
    Git,
    /// On a server.
    Remote,
    /// In a container.
    Container,
}

/// Asks whether a session is to work somewhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MoveQuestion {
    pub title: String,
    pub message: String,
    pub confirm: String,
}

/// A session that isn't started yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    /// How it shows until it is one.
    session: Arc<Session>,
    repository: Option<Repository>,
    /// The servers whose tools its agent gets.
    attached: Vec<ToAttach>,
    /// The container that is started for it.
    recipe: Option<ContainerRecipe>,
    /// Whether the user chose its agent or its model.
    is_chosen: bool,
}

impl Draft {
    /// What `defaults` say, and where they leave it open, the agent and model
    /// that the last used of `sessions` has.
    pub fn new<'a>(defaults: Defaults, sessions: impl Iterator<Item = &'a Session>) -> Self {
        let auto = || (AUTO.to_owned(), AUTO.to_owned());
        let is_set = defaults.model.is_some();
        let (tool, model) = defaults.model.or(defaults.first_model).unwrap_or_else(auto);
        let model = if model.is_empty() {
            AUTO.to_owned()
        } else {
            model
        };
        let mut session = Session {
            id: ID.to_owned(),
            title: UNNAMED.to_owned(),
            project_path: defaults.folder.unwrap_or_default(),
            status: "idle".to_owned(),
            exec_mode: "host".to_owned(),
            permission_mode: "default".to_owned(),
            use_worktree: true,
            tool,
            model_name: Some(model),
            effort: Some(USUAL_EFFORT.to_owned()),
            ..Session::default()
        };
        if is_set {
            session.effort = defaults.effort.or(session.effort);
        } else if let Some(last) = last_used(sessions) {
            session.tool.clone_from(&last.tool);
            session.model_name.clone_from(&last.model_name);
            let effort = last.effort.clone().filter(|effort| !effort.is_empty());
            session.effort = effort.or(session.effort);
        }
        Self {
            session: Arc::new(session),
            repository: None,
            attached: Vec::new(),
            recipe: None,
            is_chosen: false,
        }
    }

    /// The session behind Fleet's own chat, which starts with what the user
    /// writes to Fleet first. It goes by the providers' page alone, not by what
    /// new sessions are to have or the last one had.
    pub fn of_fleet(defaults: Defaults) -> Self {
        let mut draft = Self::new(Defaults::default(), std::iter::empty());
        let model = defaults.first_model.map(|(_, model)| model);
        let session = draft.session_mut();
        FLEETS_AGENT.clone_into(&mut session.tool);
        session.model_name = model.filter(|model| !model.is_empty());
        FLEET_ID.clone_into(&mut session.id);
        FLEET_TITLE.clone_into(&mut session.title);
        session.project_path.clear();
        "bypassPermissions".clone_into(&mut session.permission_mode);
        session.use_worktree = false;
        session.effort = None;
        draft
    }

    /// Where `session` works, to pick another place for it.
    pub fn of_session(session: &Session) -> Self {
        Self {
            session: Arc::new(session.clone()),
            repository: None,
            attached: Vec::new(),
            recipe: None,
            is_chosen: true,
        }
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    fn session_mut(&mut self) -> &mut Session {
        Arc::make_mut(&mut self.session)
    }

    /// The repository to clone when it starts.
    pub fn repository(&self) -> Option<&Repository> {
        self.repository.as_ref()
    }

    /// The folder it is to work in.
    pub fn folder(&self) -> Option<&str> {
        Some(&*self.session.project_path).filter(|folder| !folder.is_empty())
    }

    /// Whether it knows where to work, so that it can start.
    pub fn is_ready(&self) -> bool {
        self.folder().is_some() || self.repository.is_some()
    }

    /// Where it is to work, once that is picked.
    pub fn source(&self) -> Option<Source> {
        // A folder of clones on a server is one of the server's.
        if self.server().is_some() {
            return Some(Source::Remote);
        }
        let folder = self.folder();
        if self.repository.is_some() || folder.is_some_and(repository::is_clone) {
            Some(Source::Git)
        } else if self.container().is_some() {
            Some(Source::Container)
        } else {
            folder.map(|_| Source::Local)
        }
    }

    /// The container of the user's that it is to run in.
    pub fn container(&self) -> Option<&str> {
        container::of_folder(self.folder()?)
    }

    /// The container that is started for it.
    pub fn recipe(&self) -> Option<&ContainerRecipe> {
        self.recipe.as_ref()
    }

    /// The folder on this computer that it is to work in.
    pub fn folder_here(&self) -> Option<&str> {
        self.folder().filter(|folder| is_on_this_machine(folder))
    }

    /// The server it is to run on, and the folder there.
    pub fn server(&self) -> Option<(&str, &str)> {
        let session = &self.session;
        let id = session.remote_connection_id.as_deref()?;
        Some((id, session.remote_workdir.as_deref()?))
    }

    /// The servers whose tools its agent gets.
    pub fn attached(&self) -> &[ToAttach] {
        &self.attached
    }

    /// What it is to work in, as the chip over the composer says it.
    pub fn place(&self) -> Option<String> {
        if let Some(Repository { url, .. }) = &self.repository {
            let name = repository::owner_and_name(url);
            return Some(name.unwrap_or_else(|| "Repository".to_owned()));
        }
        let folder = self.folder()?;
        if let Some((_, there)) = self.server() {
            let name = folder.strip_prefix(ON_A_SERVER).unwrap_or(folder);
            let name = name.strip_suffix(there).unwrap_or(name);
            return Some(format!("{name} · {}", leaf(there)));
        }
        if let Some(name) = container::name_of(folder) {
            return Some(name);
        }
        let is_clone = repository::is_clone(folder);
        let cloned = is_clone.then(|| repository::owner_and_name(folder));
        let name = cloned.flatten();
        Some(name.unwrap_or_else(|| folder_name(folder).to_owned()))
    }

    /// Has it use an agent that can be used and a model of that agent's, now
    /// that `lineup` says which there are. What the user chose stays. Whether
    /// that changed anything.
    pub fn heal(&mut self, lineup: &Lineup) -> bool {
        if self.is_chosen || self.session.tool == AUTO {
            return false;
        }
        let connected = || lineup.agents.iter().filter(|agent| agent.connected);
        let is_fleets = self.session.id == FLEET_ID;
        let is = |agent: &&Agent| !is_fleets && agent.spec.id == self.session.tool;
        let agent = connected()
            .find(is)
            .or_else(|| connected().find(|agent| agent.is_default))
            .or_else(|| connected().next());
        // Nothing to go by yet, or nothing set up at all.
        let Some(agent) = agent else { return false };
        let tool = agent.spec.id.clone();

        let mut model = self.session.model_name.clone();
        let is_asked = ASKED.contains(&&*tool);
        // What an agent has that wasn't asked yet is only a guess.
        let is_known = lineup.found.get(&tool).is_some_and(|had| !had.is_empty());
        if is_known || !is_asked {
            let groups = lineup.groups(&tool, &[]);
            let listed = groups.iter().find(|group| group.id == tool);
            if let Some(listed) = listed {
                if let Use::Instead(other) = models::usable(&listed.models, model.as_deref()) {
                    model = Some(other.to_owned());
                }
            }
        }
        if tool == self.session.tool && model == self.session.model_name {
            return false;
        }
        let session = self.session_mut();
        let before = std::mem::replace(&mut session.tool, tool);
        session.model_name = model;
        self.agent_changed(&before);
        true
    }

    /// Takes back what the user allowed for the agent `before` alone.
    fn agent_changed(&mut self, before: &str) {
        if let Some(recipe) = &mut self.recipe {
            recipe.copies_sign_in &= self.session.tool == before;
        }
    }

    /// Whether the user chose its agent or its model.
    pub fn is_chosen(&self) -> bool {
        self.is_chosen
    }

    /// Takes what the user chose for it.
    pub fn change(&mut self, change: &SessionChange) {
        self.is_chosen |= change.tool.is_some() || change.model_name.is_some();
        let before = self.session.tool.clone();
        change.apply(self.session_mut());
        self.agent_changed(&before);
    }

    /// Has it work in `folder`.
    pub fn pick_folder(&mut self, folder: &str) {
        self.repository = None;
        self.leave_server();
        self.session_mut().project_path = folder.to_owned();
    }

    /// Has its agent run on `server`, in the folder `path` there.
    pub fn run_on(&mut self, server: &Server, path: &str) {
        self.repository = None;
        self.recipe = None;
        // It is there already.
        self.attached
            .retain(|other| other.connection_id != server.id);
        let session = self.session_mut();
        "ssh".clone_into(&mut session.exec_mode);
        session.remote_connection_id = Some(server.id.clone());
        session.remote_workdir = Some(path.to_owned());
        session.project_path = format!("{ON_A_SERVER}{}{path}", server.setup.name);
        session.use_worktree = false;
        let mode = capped(server.setup.policy, &session.permission_mode, &session.tool);
        session.permission_mode = mode.to_owned();
    }

    /// Runs here again, unless it does. A container that is to be started for it
    /// gets another folder.
    fn leave_server(&mut self) {
        let is_run = self.recipe.is_some();
        let session = self.session_mut();
        if is_run {
            return;
        }
        "host".clone_into(&mut session.exec_mode);
        session.remote_connection_id = None;
        session.remote_workdir = None;
    }

    /// Has it run in the user's container `id`, in the folder `path` there.
    pub fn attach_container(&mut self, id: &str, path: &str) {
        self.repository = None;
        self.leave_container();
        self.leave_server();
        let session = self.session_mut();
        "docker-attach".clone_into(&mut session.exec_mode);
        let between = if path.starts_with('/') { "" } else { "/" };
        session.project_path = format!("{IN_A_CONTAINER}{id}{between}{path}");
    }

    /// Has a container started for it as `recipe` says, with its folder in it.
    pub fn run_in_container(&mut self, recipe: ContainerRecipe) {
        "docker-run".clone_into(&mut self.session_mut().exec_mode);
        self.recipe = Some(recipe);
    }

    /// Leaves the container that it was to run in. Without that, one attached to
    /// it has no folder.
    pub fn leave_container(&mut self) {
        self.recipe = None;
        let is_inside = self.container().is_some();
        let session = self.session_mut();
        if session.exec_mode.starts_with("docker") {
            "host".clone_into(&mut session.exec_mode);
        }
        if is_inside {
            session.project_path.clear();
        }
    }

    /// Gives its agent the tools of the server `id`, which start in `folder`
    /// there, or in its usual one.
    pub fn attach(&mut self, id: &str, folder: Option<&str>) {
        self.change_attached(Change::Attach(ToAttach {
            connection_id: id.to_owned(),
            workdir: folder.map(str::to_owned),
        }));
    }

    /// Changes the servers whose tools its agent gets.
    pub fn change_attached(&mut self, change: Change) {
        self.attached = change.of(std::mem::take(&mut self.attached));
    }

    /// Has it work in a clone of the repository at `url`.
    pub fn pick_repository(&mut self, url: &str) {
        self.leave_server();
        let url = url.to_owned();
        self.repository = Some(Repository { url, branch: None });
        self.session_mut().project_path.clear();
    }

    /// Has it work on `branch` of the repository to clone.
    pub fn pick_branch(&mut self, branch: &str) {
        if let Some(repository) = &mut self.repository {
            repository.branch = Some(branch.to_owned());
        }
    }

    /// Whether it gets a worktree of its own. In a container of the user's it
    /// gets none, whatever was chosen: its files are in there.
    pub fn gets_worktree(&self) -> bool {
        self.session.use_worktree && self.container().is_none()
    }

    /// Chooses whether it gets a worktree of its own.
    pub fn use_worktree(&mut self, yes: bool) {
        self.session_mut().use_worktree = yes;
    }

    /// Has it go on with a conversation that the agent kept.
    pub fn resume(&mut self, conversation: &str) {
        self.session_mut().claude_session_id = Some(conversation.to_owned());
    }

    /// What is to be cloned before it can start.
    pub fn to_clone(&self) -> Option<Clone> {
        let repository = self.repository.as_ref()?;
        // A worktree checks the branch out itself.
        let branch = repository.branch.clone();
        Some(Clone {
            url: repository.url.clone(),
            branch: branch.filter(|_| !self.session.use_worktree),
        })
    }

    /// What it is created with, to work in `folder`. It is called like the
    /// folder, unless the user named it.
    pub fn body(&self, folder: &str) -> NewSession {
        let session = &self.session;
        let branch = self.repository.as_ref().and_then(|own| own.branch.clone());
        let title = match &*session.title {
            "" | UNNAMED => match folder_name(folder) {
                "" => "Session",
                name => name,
            },
            title => title,
        };
        NewSession {
            title: title.to_owned(),
            project_path: folder.to_owned(),
            tool: session.tool.clone(),
            model_name: session.model_name.clone(),
            use_worktree: self.gets_worktree(),
            base_branch: branch.filter(|_| self.gets_worktree()),
            permission_mode: Some(session.permission_mode.clone()),
            effort: session.effort.clone(),
            claude_session_id: session.claude_session_id.clone(),
            agent_template: None,
            runs_at: match (self.server(), &self.recipe) {
                (Some((id, folder)), _) => Some(RunsAt::Server {
                    remote_connection_id: id.to_owned(),
                    remote_workdir: folder.to_owned(),
                }),
                (None, Some(recipe)) => Some(RunsAt::Container(recipe.clone())),
                // The folder says that it runs in one of the user's.
                (None, None) => None,
            },
        }
    }

    /// Where a session that is there already works from now on, if it is this.
    /// `cloned` is the folder that its repository was cloned to.
    pub fn new_place(&self, cloned: Option<&str>) -> Option<NewPlace> {
        if let Some((id, folder)) = self.server() {
            return Some(NewPlace::Server {
                remote_connection_id: id.to_owned(),
                remote_workdir: folder.to_owned(),
            });
        }
        let project_path = cloned.or(self.folder())?.to_owned();
        Some(match &self.recipe {
            Some(recipe) => NewPlace::Container {
                project_path,
                recipe: recipe.clone(),
            },
            None if self.container().is_some() => NewPlace::InContainer { project_path },
            None => NewPlace::Here { project_path },
        })
    }

    /// What the user is asked before a session that has talked moves here:
    /// `server` is what the server is called.
    pub fn asks_to_move(&self, server: &str) -> MoveQuestion {
        match self.server() {
            Some((_, folder)) => MoveQuestion {
                title: format!("Run this session on {server}?"),
                message: format!(
                    "The agent on {server} starts a new conversation in {folder}. This chat's \
                     messages stay here."
                ),
                confirm: format!("Run on {server}"),
            },
            None => MoveQuestion {
                title: "Run this session on this machine?".to_owned(),
                message: "The agent here starts a new conversation. This chat's messages stay \
                          here."
                    .to_owned(),
                confirm: "Run here".to_owned(),
            },
        }
    }

    /// What it can only be told once it is there.
    pub fn after(&self) -> Option<SessionChange> {
        let change = SessionChange {
            sandbox: self.session.sandbox.clone().map(Some),
            tool_overrides: self.session.tool_overrides.clone(),
            ..SessionChange::default()
        };
        (change != SessionChange::default()).then_some(change)
    }

    /// What the app says in its chat before anything is sent.
    pub fn welcome(&self) -> String {
        match self.folder() {
            None => "Pick a folder above and I'll take a look at the project before you send \
                     your first task."
                .to_owned(),
            Some(folder) => {
                let name = match folder_name(folder) {
                    "" => "the project",
                    name => name,
                };
                format!("I'll take a look at {name} before you send your first task.")
            }
        }
    }
}

/// Whether nothing was said yet in the draft's chat: the composer is in the
/// middle of the page then (`landing-layout.ts`).
pub fn is_landing(chat: &Transcript) -> bool {
    let mut messages = chat.messages.iter();
    !chat.turn.running && messages.all(|message| message.id.starts_with("welcome-"))
}

/// What the app says to a message sent before there is a folder.
pub const NO_FOLDER: &str = "I can't start without a folder.\n\nPlease **click the folder chip \
     above** and pick the project I should work in. Once it's set, send your task again and I'll \
     get to it.";

/// How long a letter of it takes to be written.
pub const LETTER: Duration = Duration::from_millis(18);

/// What the app says when a session couldn't be started, and `why`.
pub fn not_started(why: &str) -> String {
    // Git says it in several paragraphs, which bold letters don't span.
    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        "I couldn't start the session.\n\n**{why}**\n\nCheck the folder path / repo and try \
         again, or pick a different source."
    )
}

/// When `session` was last looked at.
fn touched(session: &Session) -> i64 {
    let at = session.last_accessed.as_deref();
    clock::parse(at.unwrap_or(&session.created_at)).unwrap_or(-1)
}

/// The session used last, of those that say which model they use.
fn last_used<'a>(sessions: impl Iterator<Item = &'a Session>) -> Option<&'a Session> {
    let has_model = |session: &&Session| {
        let model = session.model_name.as_deref();
        session.archived_at.is_none() && model.is_some_and(|model| !model.is_empty())
    };
    latest(sessions.filter(has_model))
}

/// The folder the user worked in last, of `sessions`.
pub fn last_folder<'a>(sessions: impl Iterator<Item = &'a Session>) -> Option<&'a str> {
    let is_here = |session: &&Session| {
        let folder = &session.project_path;
        !folder.is_empty() && is_on_this_machine(folder)
    };
    latest(sessions.filter(is_here)).map(|session| &*session.project_path)
}

/// The one touched last, and of several the first.
fn latest<'a>(sessions: impl Iterator<Item = &'a Session>) -> Option<&'a Session> {
    let mut best: Option<(i64, &Session)> = None;
    for session in sessions {
        let at = touched(session);
        if best.is_none_or(|(had, _)| at > had) {
            best = Some((at, session));
        }
    }
    best.map(|(_, session)| session)
}

/// Whether `folder` is one of this machine's, and not the marker of one in a
/// container or on a server.
pub fn is_on_this_machine(folder: &str) -> bool {
    !folder.starts_with(IN_A_CONTAINER) && !folder.starts_with(ON_A_SERVER)
}
