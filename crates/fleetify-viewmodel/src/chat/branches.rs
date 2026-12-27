//! The branches under the composer (`git/branch-strip.tsx`): where a session
//! works, and what that came from.

use fleetify_client::protocol::Session;

use crate::draft;
use crate::sessions::list::folder_name;

/// How many letters of a name a branch takes over.
const LONGEST: usize = 48;
/// What a repository's own branch is usually called.
const USUAL: [&str; 2] = ["main", "master"];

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
/// repository, or an empty one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Git {
    pub branch: Option<String>,
    pub base: Option<String>,
}

/// Where `session` works, by what `git` says about its folder. `None` when
/// there is nothing to say.
pub fn place(session: &Session, git: &Git) -> Option<Place> {
    // A session that isn't started has no name for its branch yet.
    let has_plan = !session.is_linked() && session.id != draft::ID;
    let planned = has_plan.then(|| planned_branch(session));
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
