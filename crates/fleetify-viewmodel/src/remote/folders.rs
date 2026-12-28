//! The folders of a server, to pick one from (`remote-folder-listing.tsx`,
//! `lib/server-path.ts`). A Windows server's paths start with a drive's letter
//! and have backslashes.

use fleetify_client::protocol::{Platform, ServerFolder, ServerPlace};

/// What the list of a Windows server's drives is called.
const THIS_PC: &str = "This PC";
/// How many parts a trail shows before it leaves some out.
const MOST: usize = 5;

/// What of a server the user looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browsing {
    /// The server's ID.
    pub server: String,
    /// The folder that was read last. It stays while another one is read, or
    /// can't be.
    pub folder: Option<ServerFolder>,
    pub doing: Doing,
}

/// What is under way with a server's folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    Nothing,
    Connecting,
    Reading,
    /// It couldn't read `at`, for a reason for the user.
    Failed {
        at: ServerPlace,
        why: String,
    },
}

impl Browsing {
    /// The folder that can be picked now.
    pub fn picks(&self) -> Option<&str> {
        let folder = self.folder.as_ref()?;
        let is_folder = !folder.path.is_empty() && self.doing == Doing::Nothing;
        is_folder.then_some(&*folder.path)
    }
}

/// A part of the way to a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub name: String,
    /// What a press on it opens.
    pub at: ServerPlace,
    /// The whole path, where the name doesn't say it.
    pub title: Option<String>,
}

impl Crumb {
    fn new(name: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            at: ServerPlace::Folder(path.into()),
            title: None,
        }
    }

    fn drives() -> Self {
        Self {
            name: THIS_PC.to_owned(),
            at: ServerPlace::Drives,
            title: None,
        }
    }

    fn home(path: &str) -> Self {
        Self {
            title: Some(shown(path)),
            ..Self::new("~", path)
        }
    }
}

/// The way to `folder`, the folder itself last. Within the server's `home` it
/// starts there, and a long one leaves out what is in its middle.
pub fn trail(folder: &ServerFolder, home: Option<&str>) -> Vec<Crumb> {
    let all = if is_drives(folder) {
        vec![Crumb::drives()]
    } else {
        crumbs(&folder.path, home)
    };
    if all.len() <= MOST {
        return all;
    }
    let left_out = Crumb {
        name: "…".to_owned(),
        ..all[all.len() - 4].clone()
    };
    let last = all[all.len() - 3..].to_vec();
    let mut trail = vec![all[0].clone(), left_out];
    trail.extend(last);
    trail
}

/// What ".." opens, if there is anything above `folder`.
pub fn above(folder: &ServerFolder) -> Option<ServerPlace> {
    if is_drives(folder) {
        return None;
    }
    let is_windows = folder.platform == Platform::Windows;
    parent(&folder.path)
        .map(ServerPlace::Folder)
        .or_else(|| is_windows.then_some(ServerPlace::Drives))
}

/// The folder `name` in `folder`.
pub fn inside(folder: &ServerFolder, name: &str) -> ServerPlace {
    // The drives are listed by their paths.
    let path = if is_drives(folder) {
        name.to_owned()
    } else {
        joined(&folder.path, name)
    };
    ServerPlace::Folder(path)
}

/// The last part of `path`, or all of it.
pub fn leaf(path: &str) -> &str {
    let is_split = |letter| letter == '/' || (is_drive_path(path) && letter == '\\');
    let name = path
        .trim_end_matches(is_split)
        .rsplit(is_split)
        .next()
        .unwrap_or_default();
    if name.is_empty() {
        path
    } else {
        name
    }
}

fn is_drives(folder: &ServerFolder) -> bool {
    folder.platform == Platform::Windows && folder.path.is_empty()
}

/// Whether `path` starts with a drive's letter: `C:\` or `C:/`.
fn is_drive_path(path: &str) -> bool {
    let mut letters = path.chars();
    letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        && letters.next() == Some(':')
        && matches!(letters.next(), Some('/' | '\\'))
}

fn shown(path: &str) -> String {
    if is_drive_path(path) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}

fn joined(folder: &str, name: &str) -> String {
    if is_drive_path(folder) {
        let name = name.replace('/', "\\");
        let name = name.trim_start_matches('\\');
        if name.is_empty() {
            return folder.to_owned();
        }
        return format!("{}\\{name}", folder.trim_end_matches(['/', '\\']));
    }
    let between = if folder.ends_with('/') { "" } else { "/" };
    format!("{folder}{between}{name}")
}

fn parent(path: &str) -> Option<String> {
    if is_drive_path(path) {
        let path = path.trim_end_matches(['/', '\\']);
        if path.len() <= 2 {
            return None;
        }
        let cut = path.rfind(['/', '\\']).unwrap_or_default();
        return Some(if cut <= 2 {
            format!("{}\\", &path[..2])
        } else {
            path[..cut].to_owned()
        });
    }
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        return None;
    }
    Some(match path.rfind('/') {
        None | Some(0) => "/".to_owned(),
        Some(cut) => path[..cut].to_owned(),
    })
}

fn crumbs(path: &str, home: Option<&str>) -> Vec<Crumb> {
    let home = home.unwrap_or_default();
    if is_drive_path(path) {
        let path = shown(path);
        let path = path.trim_end_matches('\\');
        let home = shown(home);
        let home = if is_drive_path(&home) {
            home.trim_end_matches('\\')
        } else {
            ""
        };
        let is_in_home = is_within(path, home, '\\', |one, other| {
            one.eq_ignore_ascii_case(other)
        });
        let (root, prefix) = if is_in_home {
            (Crumb::home(home), home)
        } else {
            let drive = format!("{}\\", &path[..2]);
            (Crumb::new(drive.clone(), drive), &path[..2])
        };
        let mut all = vec![Crumb::drives(), root];
        all.extend(parts(&path[prefix.len()..], prefix, '\\'));
        return all;
    }
    let home = home.trim_end_matches('/');
    let is_in_home = is_within(path, home, '/', |one, other| one == other);
    let (root, prefix) = if is_in_home {
        (Crumb::home(home), home)
    } else {
        (Crumb::new("/", "/"), "")
    };
    let mut all = vec![root];
    all.extend(parts(&path[prefix.len()..], prefix, '/'));
    all
}

/// Whether `path` is `home` or in it, `split` between their parts.
fn is_within(path: &str, home: &str, split: char, same: impl Fn(&str, &str) -> bool) -> bool {
    if home.is_empty() {
        return false;
    }
    let (Some(start), Some(rest)) = (path.get(..home.len()), path.get(home.len()..)) else {
        return false;
    };
    same(start, home) && (rest.is_empty() || rest.starts_with(split))
}

/// The parts of `rest`, which goes on from `prefix`.
fn parts(rest: &str, prefix: &str, split: char) -> Vec<Crumb> {
    let mut so_far = prefix.to_owned();
    let names = rest.split(split).filter(|name| !name.is_empty());
    names
        .map(|name| {
            so_far.push(split);
            so_far.push_str(name);
            Crumb::new(name, so_far.clone())
        })
        .collect()
}
