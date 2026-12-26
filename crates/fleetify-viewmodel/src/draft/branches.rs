//! The branches a folder has, and those of a repository that isn't cloned
//! yet, as the chip over the composer shows them.

use fleetify_client::protocol::RemoteBranches;
use serde_json::Value;

use super::Draft;

/// The branches of a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branches {
    pub local: Vec<String>,
    pub remote: Vec<String>,
    /// The one that is checked out.
    pub current: Option<String>,
}

impl Branches {
    /// What git said, or no branches where it said something else.
    pub fn read(said: &Value) -> Self {
        let names = |key: &str| {
            let names = said[key].as_array().into_iter().flatten();
            names.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        Self {
            local: names("local"),
            remote: names("remote"),
            current: said["current"].as_str().map(str::to_owned),
        }
    }

    /// Whether git knows of none, so the folder is no repository.
    pub fn is_empty(&self) -> bool {
        self.current.is_none() && self.local.is_empty()
    }

    /// The branch to show: without one that is checked out, the usual one.
    pub fn shown(&self) -> Option<&str> {
        let usual = || {
            let has = |name: &&str| self.local.iter().any(|branch| branch == name);
            ["main", "master"].into_iter().find(has)
        };
        self.current.as_deref().or_else(usual)
    }
}

/// Those of `branches` with `typed` in their name.
pub fn matching<'a>(branches: &'a [String], typed: &str) -> Vec<&'a str> {
    let typed = typed.trim().to_lowercase();
    let names = branches.iter().map(String::as_str);
    names
        .filter(|name| name.to_lowercase().contains(&typed))
        .collect()
}

/// The branch that checking out `remote` leaves, which has the remote's name
/// in front.
pub fn local_name(remote: &str) -> &str {
    remote.split_once('/').map_or(remote, |(_, name)| name)
}

/// What is known of git so far.
#[derive(Debug, Clone, Copy)]
pub struct Known<'a> {
    /// Whether this computer has it.
    pub has_git: bool,
    /// The branches of the draft's folder, once they were read.
    pub here: Option<&'a Branches>,
    /// Those of the repository to clone, once they were.
    pub there: Option<&'a RemoteBranches>,
    /// Whether another one is being checked out.
    pub is_switching: bool,
}

/// The part of the chip that names the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub name: String,
    pub title: String,
    pub is_enabled: bool,
}

/// How the branch of `draft` shows.
pub fn chip(draft: &Draft, known: Known) -> Chip {
    let off = |name: &str, title: &str| Chip {
        name: name.to_owned(),
        title: title.to_owned(),
        is_enabled: false,
    };
    if !has_git_for(draft, known.has_git) {
        return off("Branch", "Git not detected — install Git to use branches");
    }
    if let Some(repository) = draft.repository() {
        let usual = known
            .there
            .and_then(|there| there.default_branch.as_deref());
        let title = match &repository.branch {
            Some(branch) => format!("Cloning '{branch}'. Click to change."),
            None => "Repo's default branch. Click to pick another.".to_owned(),
        };
        let name = repository.branch.as_deref().or(usual);
        return Chip {
            name: name.unwrap_or("default").to_owned(),
            title,
            is_enabled: true,
        };
    }
    if draft.folder().is_none() {
        return off("Branch", "Pick a folder first to see branches");
    }
    if known.here.is_some_and(Branches::is_empty) {
        return off("Branch", "Git unavailable in this folder");
    }
    let name = known.here.and_then(Branches::shown).unwrap_or("—");
    Chip {
        name: name.to_owned(),
        title: if known.is_switching {
            "Switching branch…".to_owned()
        } else {
            format!("On '{name}'. Click to switch.")
        },
        is_enabled: true,
    }
}

/// Whether it can get a worktree of its own.
pub fn can_have_worktree(draft: &Draft, has_git: bool) -> bool {
    has_git_for(draft, has_git) && draft.is_ready()
}

/// Whether there is something for git to work on: not in a container of the
/// user's, whose files are in there.
fn has_git_for(draft: &Draft, has_git: bool) -> bool {
    has_git && draft.container().is_none()
}

/// What the part of the chip says that turns the worktree on and off.
pub fn worktree_title(draft: &Draft, has_git: bool) -> &'static str {
    if !has_git_for(draft, has_git) {
        "Git not detected — worktrees require Git"
    } else if !draft.is_ready() {
        "Pick a folder or repo first"
    } else if draft.gets_worktree() {
        "Working in an isolated worktree — parallel-safe. Click to disable."
    } else {
        "Working directly in the project — no worktree. Click to enable."
    }
}
