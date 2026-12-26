//! The terminals of the workspace (`workspace/panes/terminal-view.tsx`): each
//! session has its own.

use fleetify_client::protocol::Session;

/// How large letters can be, in pixels.
pub const SIZES: [u8; 6] = [11, 12, 13, 14, 15, 16];
pub const USUAL_SIZE: u8 = 13;

/// One of the terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalShell")
)]
pub struct Shell {
    pub id: u32,
    pub name: String,
}

/// The terminals of a session, of which one shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shells {
    all: Vec<Shell>,
    front: u32,
    /// How many there have been.
    made: u32,
}

impl Default for Shells {
    fn default() -> Self {
        let mut shells = Self {
            all: Vec::new(),
            front: 0,
            made: 0,
        };
        shells.add();
        shells
    }
}

impl Shells {
    pub fn all(&self) -> &[Shell] {
        &self.all
    }

    /// The one that shows.
    pub fn front(&self) -> u32 {
        self.front
    }

    /// Opens one more, in front of the others. Returns its ID.
    pub fn add(&mut self) -> u32 {
        self.made += 1;
        self.all.push(Shell {
            id: self.made,
            name: format!("Terminal {}", self.made),
        });
        self.front = self.made;
        self.made
    }

    pub fn show(&mut self, id: u32) {
        if self.all.iter().any(|shell| shell.id == id) {
            self.front = id;
        }
    }

    /// Gives one another name, unless that is empty.
    pub fn rename(&mut self, id: u32, name: &str) {
        let name = name.trim();
        let shell = self.all.iter_mut().find(|shell| shell.id == id);
        if let Some(shell) = shell.filter(|_| !name.is_empty()) {
            name.clone_into(&mut shell.name);
        }
    }

    /// Closes one. The next shows then, else the one before. Whether none is
    /// left.
    pub fn close(&mut self, id: u32) -> bool {
        if let Some(at) = self.all.iter().position(|shell| shell.id == id) {
            self.all.remove(at);
            if self.front == id {
                let next = self.all.get(at).or(self.all.last());
                self.front = next.map_or(0, |shell| shell.id);
            }
        }
        self.all.is_empty()
    }
}

/// Where a session's terminal works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Works {
    /// In a folder of this computer's, or in the user's home without one.
    Here(Option<String>),
    /// On the server with this ID.
    On(String),
}

/// Where the terminals of `session` work: where its agent does.
pub fn works(session: &Session) -> Works {
    let server = session.remote_connection_id.as_ref();
    if let Some(server) = server.filter(|_| session.exec_mode == "ssh") {
        return Works::On(server.clone());
    }
    let own = session.worktree_path.as_deref();
    let folder = own.into_iter().chain([&*session.project_path]);
    let mut folder = folder.filter(|folder| !folder.is_empty() && !folder.contains("://"));
    Works::Here(folder.next().map(str::to_owned))
}
