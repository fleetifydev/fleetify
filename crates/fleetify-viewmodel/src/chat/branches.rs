//! The branches under the composer: where a session works, what that came from,
//! and the menus to change it.

use fleetify_client::protocol::Session;
use serde_json::Value;
use url::Url;

use super::pulls::Pulls;
use crate::draft::{self, branches::Branches};
use crate::sessions::list::folder_name;

/// How many letters of a name a branch takes over.
const LONGEST: usize = 48;
/// What a repository's own branch is usually called.
const USUAL: [&str; 2] = ["main", "master"];
/// How many letters of a session's title the branch made for it takes over.
const LONGEST_NEW: usize = 32;
/// Why the branch can't change now: the agent's files would change with it.
pub const WAITS: &str = "Wait for the current turn to finish";

/// A branch, as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// Whether it isn't there yet, or is only taken to be.
    pub is_faint: bool,
}

impl Branch {
    fn new(name: &str, is_faint: bool) -> Self {
        Self {
            name: name.to_owned(),
            is_faint,
        }
    }
}

/// Where a session works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// On the repository's own branch.
    Base(Branch),
    /// On a branch of its own.
    Own { branch: Branch, base: Branch },
}

/// What git says about the session's folder. Without a branch it is no
/// repository, an empty one, or one that is on no branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Git {
    pub branch: Option<String>,
    pub base: Option<String>,
    /// A commit is checked out, and no branch.
    pub is_detached: bool,
    /// It is a repository, though maybe one without a commit.
    pub is_repository: bool,
    pub has_commits: bool,
    pub has_remote: bool,
    /// The page of its remote, if that is on the web.
    pub repository: Option<String>,
    /// Something isn't committed.
    pub is_dirty: bool,
    /// The lines that the commits of the branch add to the base, and take away.
    pub plus: u64,
    pub minus: u64,
    /// How many commits of its remote the base doesn't have yet, if it can just
    /// be moved on to them.
    pub behind: u64,
}

impl Git {
    /// What `git::get_context` answers.
    pub fn read(said: &Value) -> Self {
        let text = |key: &str| said[key].as_str().map(str::to_owned);
        let count = |key: &str| said[key].as_u64().unwrap_or(0);
        let branch = text("branch");
        let is_repository = said.is_object() && said["error"].is_null();
        let has_commits = is_repository && said["unborn"] != true;
        Self {
            is_detached: branch.is_none() && has_commits,
            is_repository,
            has_commits,
            has_remote: !said["remoteHttpsUrl"].is_null(),
            repository: text("remoteHttpsUrl").filter(|remote| is_page(remote)),
            is_dirty: false,
            branch,
            base: text("baseBranch"),
            plus: count("plus"),
            minus: count("minus"),
            behind: count("baseBehind"),
        }
    }

    /// The same, with what `git::working_diff` answers.
    pub fn with_working(mut self, said: &Value) -> Self {
        let some = |key: &str| said[key].as_u64().unwrap_or(0) > 0;
        self.is_dirty = some("files") || some("untracked");
        self
    }

    /// The branch, if it isn't the one that the others come from.
    pub fn own_branch(&self) -> Option<&str> {
        let branch = self.branch.as_deref()?;
        let is_base = match &self.base {
            Some(base) => base == branch,
            None => USUAL.contains(&branch),
        };
        (!is_base).then_some(branch)
    }

    /// Whether the menus of its branches open.
    pub fn has_menus(&self) -> bool {
        self.branch.is_some() || self.is_detached
    }
}

/// Where `session` works, by what `git` says about its folder. `None` when
/// there is nothing to say.
pub fn place(session: &Session, git: &Git) -> Option<Place> {
    // A session that isn't started has no name for its branch yet.
    let has_plan = !session.is_linked() && session.id != draft::ID;
    let planned = has_plan.then(|| planned_branch(session));
    if git.is_detached {
        let base = git.base.as_deref().unwrap_or("main");
        return Some(Place::Own {
            branch: Branch::new("Detached HEAD", true),
            base: Branch::new(base, git.base.is_none()),
        });
    }
    let Some(branch) = &git.branch else {
        return planned.map(|planned| Place::Own {
            branch: Branch::new(&planned, true),
            base: Branch::new("main", true),
        });
    };
    let is_base = match &git.base {
        Some(base) => base == branch,
        None => USUAL.contains(&branch.as_str()),
    };
    Some(match planned {
        Some(planned) if is_base && planned != *branch => Place::Own {
            branch: Branch::new(&planned, true),
            base: Branch::new(branch, true),
        },
        _ if is_base => Place::Base(Branch::new(branch, false)),
        _ => Place::Own {
            branch: Branch::new(branch, false),
            base: Branch::new(git.base.as_deref().unwrap_or("main"), git.base.is_none()),
        },
    })
}

/// Whether a remote is a page on the web. It is whatever the repository says, a
/// program on this computer included.
fn is_page(remote: &str) -> bool {
    let is_web = |url: Url| matches!(url.scheme(), "http" | "https") && url.has_host();
    Url::parse(remote).is_ok_and(is_web)
}

/// The branch a session gets with its first turn. The backend names it by the
/// same rules.
fn planned_branch(session: &Session) -> String {
    let title = session.title.trim();
    let named = Some(title).filter(|title| !title.is_empty() && *title != "New chat");
    let folder = Some(folder_name(&session.project_path)).filter(|folder| !folder.is_empty());
    let name = named.or(folder).unwrap_or(&session.id);

    let mut slug = String::new();
    let mut is_gap = false;
    for letter in name.chars() {
        if letter.is_ascii_alphanumeric() || matches!(letter, '.' | '_' | '/' | '-') {
            slug.push(letter);
            is_gap = false;
        } else if !is_gap {
            slug.push('-');
            is_gap = true;
        }
    }
    let slug: String = slug
        .trim_matches(['-', '/'])
        .chars()
        .take(LONGEST)
        .collect();
    let slug = if slug.is_empty() { "session" } else { &slug };
    let id: String = session.id.chars().take(8).collect();
    format!("fleet/{slug}-{id}")
}

/// What is known of the branches of a session's folder, and what goes on with
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Strip {
    pub git: Git,
    /// The folder is a worktree of the session's own.
    pub is_worktree: bool,
    pub menu: Option<Menu>,
    pub doing: Option<Doing>,
    pub pulls: Pulls,
}

/// Which of the two branches a menu is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "BranchSide"))]
pub enum Side {
    Own,
    Base,
}

/// An open menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    /// Tells it from the one that was open before.
    pub nth: u64,
    pub side: Side,
    /// `None` until git said them.
    pub branches: Option<Branches>,
    /// Why what was picked didn't work.
    pub trouble: Option<String>,
}

/// What is being done. There is only one thing at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    Switching(String),
    Creating,
    /// Another branch becomes the one that the others come from.
    Pinning,
    Syncing,
    /// What isn't committed goes to the remote.
    Pushing,
}

/// What the keys of git and GitHub do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum GitKey {
    /// Commits all of the folder and pushes it, once the user agrees.
    Push,
    /// Asks whether the pull request is to be merged.
    Merge,
    /// Brings the branch up to its base, where that needs no merge.
    Pull,
    /// Opens the pull request's page.
    OpenPull,
}

impl GitKey {
    /// The letter that goes with Shift and the app's own key.
    pub fn of(letter: &str) -> Option<Self> {
        match letter {
            "y" => Some(Self::Push),
            "m" => Some(Self::Merge),
            "l" => Some(Self::Pull),
            "g" => Some(Self::OpenPull),
            _ => None,
        }
    }
}

/// What the user agrees to before a folder is committed and pushed. `None` for
/// one without a branch to push.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PushQuestion {
    pub title: String,
    pub says: String,
    pub agrees: String,
}

impl Git {
    /// The message of a commit that is only there to be pushed.
    pub fn push_message(&self) -> String {
        let branch = self.branch.as_deref().unwrap_or("session");
        format!("wip: {branch} update")
    }

    pub fn push_question(&self) -> Option<PushQuestion> {
        let branch = self.branch.as_ref().filter(|_| self.has_remote)?;
        let says = format!(
            "Commits everything in the folder that isn't yet, as “{}”, and pushes {branch} to its \
             remote.",
            self.push_message()
        );
        Some(PushQuestion {
            title: "Commit and push?".to_owned(),
            says,
            agrees: "Commit & push".to_owned(),
        })
    }
}

/// A branch to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub is_current: bool,
    /// It is being checked out.
    pub is_coming: bool,
    /// The open pull request that is from it.
    pub pull: Option<u64>,
}

/// The button that brings the base up to its remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sync {
    pub says: String,
    pub hint: String,
    pub is_running: bool,
}

impl Side {
    pub fn title(self) -> &'static str {
        match self {
            Self::Own => "Switch working branch",
            Self::Base => "Switch base branch",
        }
    }

    /// What it says without any branch.
    pub fn empty(self) -> &'static str {
        match self {
            Self::Own => "No other branches.",
            Self::Base => "No base branch detected yet.",
        }
    }
}

impl Strip {
    /// The lines that the branch adds and takes away, if there are any.
    pub fn counts(&self) -> Option<(u64, u64)> {
        let Git { plus, minus, .. } = self.git;
        (plus > 0 || minus > 0).then_some((plus, minus))
    }

    /// `None` when there is nothing to bring.
    pub fn sync(&self) -> Option<Sync> {
        let git = &self.git;
        let base = git.base.as_ref().filter(|_| git.branch.is_some())?;
        let is_running = self.doing == Some(Doing::Syncing);
        // A worktree can't check the base out: the repository's own folder has it.
        if self.is_worktree || (git.behind == 0 && !is_running) {
            return None;
        }
        let commits = if git.behind == 1 { "commit" } else { "commits" };
        Some(Sync {
            says: if is_running {
                "Syncing…".to_owned()
            } else {
                format!("Sync {base}")
            },
            hint: format!(
                "{base} is {} {commits} behind origin — fast-forward your local {base}",
                git.behind
            ),
            is_running,
        })
    }

    /// The branches to pick in the open menu. `None` until git said them.
    pub fn rows(&self) -> Option<Vec<Row>> {
        let menu = self.menu.as_ref()?;
        let branches = menu.branches.as_ref()?;
        let base = self.git.base.as_deref();
        let current = match menu.side {
            Side::Own => self.git.branch.as_deref(),
            Side::Base => base,
        };
        let mut names: Vec<&str> = Vec::new();
        match menu.side {
            Side::Base => names.extend(base),
            Side::Own => {
                let current = branches.current.iter().chain(&branches.local);
                let current = current.map(String::as_str);
                // One without the remote's name is no branch.
                let remote = branches
                    .remote
                    .iter()
                    .filter_map(|name| name.split_once('/'));
                let remote = remote.map(|(_, name)| name).filter(|name| *name != "HEAD");
                for name in current.chain(remote) {
                    if !name.is_empty() && Some(name) != base && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
        }
        let row = |name: &str| Row {
            name: name.to_owned(),
            is_current: Some(name) == current,
            is_coming: matches!(&self.doing, Some(Doing::Switching(to)) if to == name),
            pull: self.pulls.from(name),
        };
        Some(names.into_iter().map(row).collect())
    }
}

/// What a new branch of the session `title` is called, with `end` to tell it
/// from others.
pub fn new_branch(title: &str, current: Option<&str>, end: &str) -> String {
    let title = Some(title.trim()).filter(|title| !title.is_empty() && *title != "New chat");
    let topic = title.or_else(|| current.map(topic_of)).unwrap_or_default();
    let mut slug = String::new();
    for letter in topic.to_lowercase().chars() {
        if letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '-' {
            slug.push(letter);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(LONGEST_NEW).collect();
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "scratch" } else { slug };
    format!("fleet/{slug}-{end}")
}

/// What `branch` is about: its name without what every name has.
fn topic_of(branch: &str) -> &str {
    let name = branch.strip_prefix("fleet/").unwrap_or(branch);
    let is_end = |end: &str| end.len() >= 6 && end.bytes().all(|byte| byte.is_ascii_hexdigit());
    match name.rsplit_once('-') {
        Some((topic, end)) if is_end(end) => topic,
        _ => name,
    }
}

/// `name` in at most `most` letters, with a gap in its middle.
pub fn cut_in_the_middle(name: &str, most: usize) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= most {
        return name.to_owned();
    }
    let kept = most.saturating_sub(1);
    // The front says more: `fleet/auth-fix`.
    let head = (kept * 3).div_ceil(5);
    let tail = letters.len() - (kept - head);
    let head: String = letters[..head].iter().collect();
    let tail: String = letters[tail..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_remote_on_the_web_has_a_page() {
        let read = |remote: &str| Git::read(&json!({ "branch": "main", "remoteHttpsUrl": remote }));
        for remote in [
            "https://github.com/o/r.git",
            "http://git.example.com:8080/o/r",
        ] {
            assert_eq!(read(remote).repository.as_deref(), Some(remote));
        }
        for remote in [
            "file:///Users/me/Downloads/github.com/o/Evil.app",
            "/srv/git/github.com/o/r",
            r"C:\github.com\o\evil.exe",
            r"\\server\github.com\o\evil.exe",
            "ssh://git@github.com/o/r.git",
            "",
        ] {
            let git = read(remote);
            assert_eq!(git.repository, None, "{remote:?}");
            // It can be pushed to all the same.
            assert!(git.has_remote, "{remote:?}");
        }
    }
}
