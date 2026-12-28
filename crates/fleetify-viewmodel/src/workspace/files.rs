//! The files of a session's folder (`workspace/panes/files-view.tsx`): the tree
//! of its folders as rows, what git says of them, and what was searched for.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fleetify_client::protocol::{FolderEntry, FoundFile, GitState, TextHit};
use serde::{Deserialize, Serialize};

/// How many names a search shows, and how many lines.
pub const MOST_NAMES: u32 = 120;
pub const MOST_LINES: u32 = 200;
/// How many lines of one file show.
const LINES_OF_FILE: usize = 20;

/// How narrow and how wide the tree can be made.
pub const NARROWEST: u16 = 160;
pub const WIDEST: u16 = 520;

/// Where the tree is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum TreePlace {
    /// On the right, and over the file where there is no room for both.
    #[default]
    Auto,
    Left,
    Right,
}

/// How the files show, in every session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
#[serde(default, rename_all = "camelCase")]
pub struct FilesSettings {
    pub has_tree: bool,
    pub place: TreePlace,
    pub width: u16,
    pub wraps: bool,
    pub saves_itself: bool,
    /// How many spaces wide a tab is.
    pub tab: u8,
}

impl Default for FilesSettings {
    fn default() -> Self {
        Self {
            has_tree: true,
            place: TreePlace::Auto,
            width: 240,
            wraps: true,
            saves_itself: true,
            tab: 4,
        }
    }
}

impl FilesSettings {
    /// How wide the tree is in a view `whole` wide, and whether it lies over the
    /// file.
    pub fn tree(&self, whole: f32, has_file: bool) -> (f32, bool) {
        let lies_over = self.place == TreePlace::Auto && has_file && whole > 0.0 && whole < 480.0;
        let width = if lies_over {
            (whole - 40.0).min(280.0)
        } else {
            f32::from(self.width).min((whole - 280.0).max(180.0))
        };
        (width, lies_over)
    }
}

/// What git says of a file, or of what is in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "FileMark"))]
pub enum Mark {
    Changed,
    New,
}

impl Mark {
    pub fn letter(self) -> &'static str {
        match self {
            Self::Changed => "M",
            Self::New => "U",
        }
    }
}

/// What git says of all files, by their paths from the folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    files: HashMap<String, Mark>,
    folders: HashMap<String, Mark>,
    /// Folders that git knows nothing in.
    new_folders: Vec<String>,
}

impl Marks {
    pub fn of(state: &GitState) -> Self {
        let mut marks = Self::default();
        for path in &state.untracked {
            marks.put(path, Mark::New);
        }
        for path in state.staged.iter().chain(&state.modified) {
            marks.put(path, Mark::Changed);
        }
        marks
    }

    fn put(&mut self, path: &str, mark: Mark) {
        let folder = path.strip_suffix('/');
        let own = folder.unwrap_or(path);
        if folder.is_some() {
            self.new_folders.push(own.to_owned());
            self.fold(own, mark);
        } else {
            self.files.insert(own.to_owned(), mark);
        }
        for (at, _) in own.match_indices('/') {
            self.fold(&own[..at], mark);
        }
    }

    /// A folder with something that changed is one that changed.
    fn fold(&mut self, folder: &str, mark: Mark) {
        let kept = self.folders.entry(folder.to_owned()).or_insert(mark);
        if mark == Mark::Changed {
            *kept = mark;
        }
    }

    pub fn file(&self, path: &str) -> Option<Mark> {
        self.files.get(path).copied().or_else(|| self.above(path))
    }

    pub fn folder(&self, path: &str) -> Option<Mark> {
        self.folders.get(path).copied().or_else(|| self.above(path))
    }

    fn above(&self, path: &str) -> Option<Mark> {
        let mut new = self.new_folders.iter();
        let is_in = |folder: &String| {
            let rest = path.strip_prefix(&**folder);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        new.any(is_in).then_some(Mark::New)
    }
}

/// What a row of the tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TreeKind {
    File,
    Folder {
        is_open: bool,
    },
    /// Says that the open folder above has nothing in it.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TreeRow {
    pub kind: TreeKind,
    pub path: String,
    /// From the session's folder.
    pub relative: String,
    pub name: String,
    pub depth: u32,
    pub mark: Option<Mark>,
}

/// Folders first, and by their names.
pub fn sorted(mut entries: Vec<FolderEntry>) -> Vec<FolderEntry> {
    entries.sort_by_cached_key(|entry| {
        let name = entry.name.to_lowercase();
        (!entry.is_folder(), name, entry.name.clone())
    });
    entries
}

/// The rows of the folder `root`, with those of the folders in it that are
/// `open` and were read. None until it was read itself.
pub fn rows(
    root: &str,
    read: &HashMap<String, Arc<Vec<FolderEntry>>>,
    open: &HashSet<String>,
    marks: &Marks,
) -> Option<Vec<TreeRow>> {
    let mut rows = Vec::new();
    // What is left of each folder that is gone through, the innermost last.
    let mut left = vec![read.get(root)?.iter()];
    while let Some(entries) = left.last_mut() {
        let Some(entry) = entries.next() else {
            left.pop();
            continue;
        };
        let depth = left.len() as u32 - 1;
        let relative = relative(root, &entry.path);
        let is_open = entry.is_folder() && open.contains(&entry.path);
        rows.push(TreeRow {
            kind: if entry.is_folder() {
                TreeKind::Folder { is_open }
            } else {
                TreeKind::File
            },
            mark: if entry.is_folder() {
                marks.folder(&relative)
            } else {
                marks.file(&relative)
            },
            path: entry.path.clone(),
            relative,
            name: entry.name.clone(),
            depth,
        });
        let Some(inside) = read.get(&entry.path).filter(|_| is_open) else {
            continue;
        };
        if inside.is_empty() {
            rows.push(TreeRow {
                kind: TreeKind::Nothing,
                path: format!("{}/", entry.path),
                relative: String::new(),
                name: "Empty".to_owned(),
                depth: depth + 1,
                mark: None,
            });
        }
        left.push(inside.iter());
    }
    Some(rows)
}

/// The path from the folder `root`, or all of it for one that isn't in there.
pub fn relative(root: &str, path: &str) -> String {
    let rest = path.strip_prefix(root);
    let rest = rest.and_then(|rest| rest.strip_prefix(['/', '\\']));
    rest.map_or_else(|| path.to_owned(), |rest| rest.replace('\\', "/"))
}

/// The folders between `root` and what is at `path`, the outermost first.
pub fn folders_to(root: &str, path: &str) -> Vec<String> {
    let Some(rest) = path
        .strip_prefix(root)
        .filter(|rest| rest.starts_with(['/', '\\']))
    else {
        return Vec::new();
    };
    let ends = rest.match_indices(['/', '\\']).skip(1);
    ends.map(|(at, _)| format!("{root}{}", &rest[..at]))
        .collect()
}

/// The parts of a path in the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Crumb {
    pub name: String,
    /// The folder that it opens in the tree. The file itself, and what isn't in
    /// the session's folder, open none.
    pub folder: Option<String>,
}

pub fn crumbs(root: &str, path: &str) -> Vec<Crumb> {
    let folders = folders_to(root, path);
    let shown = relative(root, path);
    let names = shown.split('/').filter(|name| !name.is_empty()).enumerate();
    let crumb = |(nth, name): (usize, &str)| Crumb {
        name: name.to_owned(),
        folder: folders.get(nth).cloned(),
    };
    names.map(crumb).collect()
}

/// What a file can be shown as besides its text.
pub fn is_markdown(path: &str) -> bool {
    let ending = path
        .rsplit_once('.')
        .map(|(_, ending)| ending.to_lowercase());
    matches!(ending.as_deref(), Some("md" | "mdx" | "markdown"))
}

/// The icon of a file in the tree (`FileGlyph`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TreeGlyph {
    Note,
    Picture,
    Code,
    File,
}

pub fn glyph_of(name: &str) -> TreeGlyph {
    let ending = name
        .rsplit_once('.')
        .map(|(_, ending)| ending.to_lowercase());
    match ending.as_deref().unwrap_or_default() {
        "md" | "mdx" | "markdown" | "txt" | "rst" => TreeGlyph::Note,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "icns" | "avif" | "bmp" => {
            TreeGlyph::Picture
        }
        "js" | "jsx" | "mjs" | "mjsx" | "ts" | "tsx" | "mts" | "mtsx" | "cjs" | "rs" | "py"
        | "go" | "rb" | "java" | "kt" | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs"
        | "php" | "sh" | "zsh" | "bash" | "toml" | "yml" | "yaml" | "json" | "json5" | "jsonc"
        | "xml" | "htm" | "html" | "css" | "scss" | "sass" | "less" | "vue" | "svelte" | "sql"
        | "graphql" | "gql" | "lua" | "dart" | "ex" | "exs" | "zig" | "nix" | "gradle" => {
            TreeGlyph::Code
        }
        _ => TreeGlyph::File,
    }
}

/// What is typed in the field over the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Query<'a> {
    /// Nothing: the tree shows.
    None,
    /// A part of a file's name.
    Name(&'a str),
    /// A part of a line in a file, which can still be empty.
    Text(&'a str),
}

impl<'a> Query<'a> {
    pub fn of(typed: &'a str) -> Self {
        let typed = typed.trim();
        match typed.strip_prefix('?') {
            _ if typed.is_empty() => Self::None,
            Some(text) => Self::Text(text.trim()),
            None => Self::Name(typed),
        }
    }
}

/// A row of what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FoundRow {
    pub path: String,
    pub relative: String,
    /// The file's name, or the line.
    pub text: String,
    /// The folder it is in.
    pub folder: String,
    pub mark: Option<Mark>,
    /// How many lines of the file have it.
    pub count: Option<u32>,
    /// The line that it opens the file at.
    pub line: Option<u32>,
    /// It is one of the lines under its file.
    pub is_line: bool,
}

fn parts(relative: &str) -> (&str, &str) {
    relative.rsplit_once('/').unwrap_or(("", relative))
}

/// Of the files whose names have what is searched for.
pub fn found_names(found: &[FoundFile], marks: &Marks) -> Vec<FoundRow> {
    let found = found.iter().filter(|file| !file.is_folder());
    let row = |file: &FoundFile| FoundRow {
        path: file.path.clone(),
        text: file.name.clone(),
        folder: parts(&file.relative).0.to_owned(),
        mark: marks.files.get(&file.relative).copied(),
        relative: file.relative.clone(),
        count: None,
        line: None,
        is_line: false,
    };
    found.map(row).collect()
}

/// Of the lines that have it, each under its file, and what is said over them.
pub fn found_lines(root: &str, hits: &[TextHit]) -> (String, Vec<FoundRow>) {
    let mut files: Vec<(&str, Vec<&TextHit>)> = Vec::new();
    let mut places = HashMap::new();
    for hit in hits {
        let nth = *places.entry(&*hit.path).or_insert_with(|| {
            files.push((&hit.path, Vec::new()));
            files.len() - 1
        });
        files[nth].1.push(hit);
    }
    let more = if hits.len() >= MOST_LINES as usize {
        "+"
    } else {
        ""
    };
    let s = if files.len() == 1 { "file" } else { "files" };
    let says = format!("{}{more} results in {} {s}", hits.len(), files.len());
    let mut rows = Vec::new();
    for (relative, hits) in files {
        let (folder, name) = parts(relative);
        let path = format!("{root}/{relative}");
        let row = |text: &str, line: u32, is_line: bool| FoundRow {
            path: path.clone(),
            relative: relative.to_owned(),
            text: text.to_owned(),
            folder: folder.to_owned(),
            mark: None,
            count: (!is_line).then_some(hits.len() as u32),
            line: Some(line),
            is_line,
        };
        rows.push(row(name, hits[0].line, false));
        let lines = hits.iter().take(LINES_OF_FILE);
        rows.extend(lines.map(|hit| row(&hit.text, hit.line, true)));
    }
    (says, rows)
}

/// Why something can't have this name, if it can't.
pub fn name_problem(name: &str) -> Option<&'static str> {
    match name {
        "" => Some("Type a name."),
        "." | ".." => Some("That name isn't allowed."),
        _ if name.contains(['/', '\\', '\0']) => Some("A name can't hold a slash."),
        _ => None,
    }
}

/// How much of a name is selected as it is changed: all but its ending, in
/// bytes.
pub fn stem(name: &str) -> usize {
    name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len())
}

/// Says why a file doesn't show.
pub fn cant_show(why: &str) -> String {
    let lower = why.to_lowercase();
    if ["binary", "utf", "invalid"]
        .iter()
        .any(|word| lower.contains(word))
    {
        "It isn’t a text file.".to_owned()
    } else {
        why.to_owned()
    }
}
