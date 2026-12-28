//! The card on which Fleet asks for what it couldn't tell of a new agent: the
//! server or the folder to work in (`chat/spawn-form-card.tsx`).

use fleetify_client::protocol::{Server, ServerMode, SpawnDraft, SpawnForm, SpawnStatus};

use crate::js;
use crate::remote::{standing, Servers};

/// How much of the agent's first task the card shows.
const TASK: usize = 90;

/// Such a card, with what the user picked on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spawn(SpawnForm);

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "SpawnLook"))]
pub enum Look {
    /// Nothing: the user called it off.
    Gone,
    /// The agent is there.
    Made {
        name: String,
        /// Where it works.
        place: String,
        tool: Option<String>,
        session: Option<String>,
    },
    Asks {
        asks: Box<Asks>,
    },
}

/// The card while something is to be picked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "SpawnAsks"))]
pub struct Asks {
    pub title: String,
    pub tool: Option<String>,
    /// The agent, up to the mode it is in, and what comes after that.
    pub before: String,
    pub mode: String,
    pub after: String,
    /// The start of its first task.
    pub task: Option<String>,
    /// What the user approves with it, where the agent would have more
    /// permissions than the one that asked for it.
    pub approval: Option<Approval>,
    pub place: Place,
    /// The folders that Fleet thought of.
    pub folders: Vec<Folder>,
    pub error: Option<String>,
    /// The button that makes the agent.
    pub create: String,
    pub can_create: bool,
    pub is_busy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SpawnApproval")
)]
pub struct Approval {
    /// "model: provider default".
    pub facts: Vec<String>,
    pub task: String,
    /// It is too long to show at once, and has so many lines.
    pub is_long: bool,
    pub lines: u32,
}

/// Where the agent is to work.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "SpawnPlace"))]
pub enum Place {
    /// On one of these servers. None are saved where there are none.
    Servers { servers: Vec<Named> },
    /// In a folder of this server.
    OnServer {
        id: String,
        /// The server is among the user's.
        is_known: bool,
        folder: Option<String>,
    },
    /// In a folder on this computer.
    Here { folder: Option<String> },
}

/// A server, and how the connection to it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SpawnServer")
)]
pub struct Named {
    pub name: String,
    pub stands: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SpawnFolder")
)]
pub struct Folder {
    pub name: String,
    pub path: String,
}

fn some(text: Option<&String>) -> Option<&str> {
    text.map(String::as_str).filter(|text| !text.is_empty())
}

/// The server that goes by `name`: its ID, or its name in whatever case.
fn find<'a>(servers: &'a Servers, name: &str) -> Option<&'a Server> {
    servers.get(name).or_else(|| {
        let name = name.to_lowercase();
        let mut all = servers.all().iter();
        all.find(|server| server.setup.name.to_lowercase() == name)
    })
}

fn written(mode: ServerMode) -> &'static str {
    match mode {
        ServerMode::Run => "run",
        ServerMode::Attach => "attach",
    }
}

/// What is known of where the agent goes.
struct Going<'a> {
    server: Option<&'a Server>,
    /// The server's name, as far as it is known.
    name: Option<&'a str>,
    /// One is to be picked first.
    needs_server: bool,
    /// Whether it runs there, or here with its tools. Nothing for one that is
    /// here alone.
    mode: Option<ServerMode>,
}

impl Spawn {
    pub fn new(form: &SpawnForm) -> Self {
        Self(form.clone())
    }

    /// It is about a server, so the user's are to be read.
    pub fn wants_servers(&self) -> bool {
        some(self.0.draft.server.as_ref()).is_some() || self.has_gap("server")
    }

    fn has_gap(&self, field: &str) -> bool {
        self.0.gaps.iter().any(|gap| gap.field == field)
    }

    fn thought_of(&self, field: &str) -> &[String] {
        let gap = self.0.gaps.iter().find(|gap| gap.field == field);
        gap.map_or(&[], |gap| &gap.candidates)
    }

    fn going<'a>(&'a self, servers: &'a Servers) -> Going<'a> {
        let draft = &self.0.draft;
        let wanted = draft.server.as_deref().map(js::trim);
        let wanted = wanted.filter(|name| !name.is_empty());
        let server = wanted.and_then(|name| find(servers, name));
        let needs_server = self.has_gap("server") && server.is_none();
        let name = server.map(|server| &*server.setup.name).or(wanted);
        let mode = match draft.mode.as_deref() {
            Some("run") => Some(ServerMode::Run),
            Some("attach") => Some(ServerMode::Attach),
            _ => server.map(|server| server.setup.default_mode),
        };
        Going {
            server,
            name,
            needs_server,
            mode: mode.filter(|_| name.is_some() && !needs_server),
        }
    }

    fn folder(&self) -> Option<&str> {
        let folder = self.0.draft.project_path.as_deref();
        folder.filter(|folder| !js::trim(folder).is_empty())
    }

    fn is_refused(&self) -> bool {
        self.0.clamp_refused == Some(true)
    }

    fn can_create(&self, servers: &Servers) -> bool {
        let status = self.0.status;
        self.folder().is_some()
            && !self.going(servers).needs_server
            && matches!(status, SpawnStatus::Pending | SpawnStatus::Failed)
    }

    // ── What the user does ──

    /// The agent goes to the server `name`.
    pub fn pick_server(&mut self, name: &str, servers: &Servers) {
        let server = find(servers, name);
        let draft = &mut self.0.draft;
        draft.server = Some(server.map_or(name, |server| &server.id).to_owned());
        if draft.mode.is_none() {
            let mode = server.map(|server| written(server.setup.default_mode));
            draft.mode = mode.map(str::to_owned);
        }
    }

    /// It works in `folder`, on this computer or where it goes. Without one
    /// another is to be picked.
    pub fn pick_folder(&mut self, folder: Option<String>) {
        self.0.draft.project_path = folder;
    }

    /// It runs in `folder` on its server.
    pub fn pick_server_folder(&mut self, folder: String) {
        self.0.draft.project_path = Some(folder);
        self.0.draft.mode = Some(written(ServerMode::Run).to_owned());
    }

    pub fn call_off(&mut self) {
        self.0.status = SpawnStatus::Cancelled;
    }

    /// What to make the agent from, if that can be. It is being made then.
    pub fn start(&mut self, servers: &Servers) -> Option<SpawnDraft> {
        if !self.can_create(servers) {
            return None;
        }
        let Going { server, mode, .. } = self.going(servers);
        let server = server.map(|server| server.id.clone());
        let mut draft = self.0.draft.clone();
        let is_there = mode == Some(ServerMode::Run);
        draft.use_worktree = Some(draft.use_worktree == Some(true) && !is_there);
        if let Some(mode) = mode {
            draft.server = server.or(draft.server);
            draft.mode = Some(written(mode).to_owned());
        }
        if self.is_refused() {
            // The user's press is what the server wants.
            draft.override_clamp = Some(true);
        }
        self.0.status = SpawnStatus::Creating;
        self.0.error = None;
        Some(draft)
    }

    /// The agent is there as the session `made`, or why it isn't.
    pub fn end(&mut self, made: Result<String, String>) {
        match made {
            Ok(session) => {
                self.0.created_session_id = Some(session);
                self.0.status = SpawnStatus::Created;
            }
            Err(why) => {
                if why.contains("permission clamp") {
                    self.0.clamp_refused = Some(true);
                }
                self.0.error = Some(why);
                self.0.status = SpawnStatus::Failed;
            }
        }
    }

    // ── What shows ──

    pub fn look(&self, servers: &Servers) -> Look {
        match self.0.status {
            SpawnStatus::Cancelled => Look::Gone,
            SpawnStatus::Created => self.made(servers),
            SpawnStatus::Pending | SpawnStatus::Creating | SpawnStatus::Failed => Look::Asks {
                asks: Box::new(self.asks(servers)),
            },
        }
    }

    fn name(&self) -> &str {
        some(self.0.draft.title.as_ref()).unwrap_or("Agent")
    }

    fn made(&self, servers: &Servers) -> Look {
        let Going { name, mode, .. } = self.going(servers);
        let name = name.unwrap_or_default();
        let mut place = String::new();
        if mode == Some(ServerMode::Run) {
            place += &format!(" · on {name}");
        }
        if let Some(folder) = some(self.0.draft.project_path.as_ref()) {
            place += &format!(" · {folder}");
        }
        if mode == Some(ServerMode::Attach) {
            place += &format!(" · with {name}");
        }
        Look::Made {
            name: self.name().to_owned(),
            place,
            tool: self.0.draft.tool.clone(),
            session: self.0.created_session_id.clone(),
        }
    }

    fn asks(&self, servers: &Servers) -> Asks {
        let draft = &self.0.draft;
        let going = self.going(servers);
        let server = going.name.unwrap_or_default();
        let is_there = going.mode == Some(ServerMode::Run);
        let is_busy = self.0.status == SpawnStatus::Creating;
        let mode = some(draft.permission_mode.as_ref()).unwrap_or("default");
        let task = js::trim(draft.first_task.as_deref().unwrap_or_default());
        let task = (!task.is_empty() && !self.is_refused()).then(|| match js::len(task) {
            0..=TASK => task.to_owned(),
            _ => format!("{}…", js::head(task, TASK)),
        });
        let folder = some(draft.project_path.as_ref());
        let thought_of = self.thought_of("project_path").iter();
        let thought_of = thought_of.filter(|_| folder.is_none() && !going.needs_server);
        Asks {
            title: if going.needs_server {
                "Create agent — pick a server".to_owned()
            } else if is_there {
                format!("Create agent — pick a folder on {server}")
            } else {
                "Create agent — pick a folder".to_owned()
            },
            tool: draft.tool.clone(),
            before: format!(
                "{} · {} · in ",
                self.name(),
                some(draft.tool.as_ref()).unwrap_or("auto provider")
            ),
            mode: mode.to_owned(),
            after: match going.mode {
                Some(ServerMode::Run) => format!(" mode · on {server}"),
                Some(ServerMode::Attach) => format!(" mode · with {server}"),
                None => " mode".to_owned(),
            },
            task,
            approval: self.is_refused().then(|| self.approval(&going, mode)),
            place: self.place(&going, servers),
            folders: thought_of
                .map(|path| Folder {
                    name: path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned(),
                    path: path.clone(),
                })
                .collect(),
            error: self.0.error.clone(),
            create: if is_busy {
                "Creating…".to_owned()
            } else if self.is_refused() {
                format!("Create anyway in {mode}")
            } else {
                "Create".to_owned()
            },
            can_create: self.can_create(servers),
            is_busy,
        }
    }

    fn place(&self, going: &Going<'_>, servers: &Servers) -> Place {
        let folder = some(self.0.draft.project_path.as_ref()).map(str::to_owned);
        if going.needs_server {
            let named = |name: &String| Named {
                name: name.clone(),
                stands: find(servers, name).map(|server| standing(&server.state).text),
            };
            let thought_of = self.thought_of("server");
            let all = servers.all().iter().map(|server| &server.setup.name);
            return Place::Servers {
                servers: if thought_of.is_empty() {
                    all.map(named).collect()
                } else {
                    thought_of.iter().map(named).collect()
                },
            };
        }
        if going.mode != Some(ServerMode::Run) {
            return Place::Here { folder };
        }
        let id = going.server.map(|server| server.id.clone());
        Place::OnServer {
            is_known: id.is_some(),
            id: id.or(self.0.draft.server.clone()).unwrap_or_default(),
            folder,
        }
    }

    /// All that the user approves: where, with what, in which mode, and the whole
    /// task, which another agent wrote.
    fn approval(&self, going: &Going<'_>, mode: &str) -> Approval {
        /// Past either of them a task starts out short.
        const LINES: usize = 8;
        const LETTERS: usize = 600;
        let draft = &self.0.draft;
        let or =
            |text: &Option<String>, other: &str| some(text.as_ref()).unwrap_or(other).to_owned();
        let mut facts = vec![
            format!("provider: {}", or(&draft.tool, "auto")),
            format!("model: {}", or(&draft.model_name, "provider default")),
            format!("template: {}", or(&draft.agent_template, "none")),
            format!("mode: {mode}"),
        ];
        if let Some(effort) = some(draft.effort.as_ref()) {
            facts.push(format!("effort: {effort}"));
        }
        if let Some(way) = going.mode {
            let way = match way {
                ServerMode::Run => "run on server",
                ServerMode::Attach => "attached",
            };
            facts.push(format!(
                "server: {} · {way}",
                going.name.unwrap_or_default()
            ));
        }
        let folder = or(&draft.project_path, "not picked yet");
        facts.push(format!("folder: {folder}"));
        let task = draft.first_task.clone().unwrap_or_default();
        let lines = task.split('\n').count();
        Approval {
            facts,
            is_long: lines > LINES || js::len(&task) > LETTERS,
            lines: u32::try_from(lines).unwrap_or(u32::MAX),
            task,
        }
    }
}
