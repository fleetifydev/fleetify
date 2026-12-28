//! What a session's folder has changed (`workspace/panes/diff-view.tsx`): a git
//! diff by its files, and which of its lines show.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fleetify_client::protocol::Session;
use fleetify_content::code::{colors, language_of, Stretch};
use serde::{Deserialize, Serialize};

use super::shells::{works, Works};

/// How many lines more show each time after the last change.
const MORE: usize = 40;

/// What is compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "ChangesScope")
)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// What isn't committed, or else the branch.
    #[default]
    Auto,
    Branch,
    Working,
}

impl Scope {
    /// As the backend calls it, for one that isn't as usual.
    pub fn asked(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Branch => Some("branch"),
            Self::Working => Some("working"),
        }
    }
}

/// The folder whose changes show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub folder: String,
    /// The session, where the folder is on its server.
    pub session: Option<String>,
}

impl Place {
    pub fn of(session: &Session) -> Option<Self> {
        let place = match works(session) {
            Works::Here(folder) => Self {
                folder: folder?,
                session: None,
            },
            Works::On(_) => Self {
                folder: session.remote_workdir.clone()?,
                session: Some(session.id.clone()),
            },
        };
        (!place.folder.is_empty()).then_some(place)
    }

    /// Where a file of it is.
    pub fn file(&self, path: &str) -> String {
        format!("{}/{path}", self.folder.trim_end_matches(['/', '\\']))
    }
}

/// The name of the project that a session is of.
pub fn project_of(session: &Session) -> &str {
    let folder = session.project_path.trim_end_matches(['/', '\\']);
    folder.rsplit(['/', '\\']).next().unwrap_or(folder)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "ChangeStatus")
)]
pub enum Status {
    Added,
    Deleted,
    Renamed,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "ChangeKind"))]
pub enum Kind {
    Added,
    Removed,
    Same,
}

/// Which text the colours of a line are in, and the line there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    After(usize),
    Before(usize),
    /// The whole file.
    Whole(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: Arc<str>,
    pub from: From,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    old: (usize, usize),
    new: (usize, usize),
    context: Arc<str>,
    lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: Arc<str>,
    pub status: Status,
    pub added: usize,
    pub removed: usize,
    is_binary: bool,
    hunks: Vec<Hunk>,
}

/// A part of what shows of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Why there are no lines.
    Note(&'static str),
    /// Lines before the change `hunk` that stayed as they were.
    Gap {
        hunk: usize,
        count: usize,
        context: Arc<str>,
    },
    Line(Line),
    /// More of the file can show.
    More,
}

/// The colours of a file's lines, by the texts that they are in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paint {
    pub after: Vec<Vec<Stretch>>,
    pub before: Vec<Vec<Stretch>>,
    pub whole: Vec<Vec<Stretch>>,
}

impl Paint {
    pub fn of(&self, line: &Line) -> &[Stretch] {
        let (text, nth) = match line.from {
            From::After(nth) => (&self.after, nth),
            From::Before(nth) => (&self.before, nth),
            From::Whole(nth) => (&self.whole, nth),
        };
        text.get(nth).map_or(&[], Vec::as_slice)
    }
}

/// Reads a unified diff. A file that is in it twice is one: git says of one that
/// became a link, or that it was told to forget, that it is gone, and new.
pub fn parse(diff: &str) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut places: HashMap<Arc<str>, usize> = HashMap::new();
    for file in entries(diff) {
        match places.get(&file.path) {
            Some(nth) => files[*nth].join(file),
            None => {
                places.insert(file.path.clone(), files.len());
                files.push(file);
            }
        }
    }
    files
}

fn entries(diff: &str) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = Vec::new();
    // The next line of each side of the file, and of each side's own text.
    let (mut old, mut new, mut before, mut after) = (0, 0, 0, 0);
    let mut is_in_hunk = false;
    for line in diff.split('\n') {
        if line.starts_with("diff --git") {
            let name = line.split_once(" b/").map_or("file", |(_, name)| name);
            files.push(ChangedFile {
                path: name.into(),
                status: Status::Modified,
                added: 0,
                removed: 0,
                is_binary: false,
                hunks: Vec::new(),
            });
            (before, after, is_in_hunk) = (0, 0, false);
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if line.starts_with("@@") {
            let Some(hunk) = hunk(line) else {
                continue;
            };
            (old, new, is_in_hunk) = (hunk.old.0, hunk.new.0, true);
            file.hunks.push(hunk);
            continue;
        }
        if !is_in_hunk {
            if line.starts_with("new file") {
                file.status = Status::Added;
            } else if line.starts_with("deleted file") {
                file.status = Status::Deleted;
            } else if line.starts_with("rename ") {
                file.status = Status::Renamed;
            } else if line.starts_with("Binary files") {
                file.is_binary = true;
            } else if let Some(name) = line.strip_prefix("+++ b/") {
                // Surer than the first line, where a name can have " b/" in it.
                file.path = name.trim_end_matches('\t').into();
            }
            continue;
        }
        let Some(hunk) = file.hunks.last_mut() else {
            continue;
        };
        let Some(kind) = line.chars().next() else {
            continue;
        };
        let kind = match kind {
            '+' => Kind::Added,
            '-' => Kind::Removed,
            ' ' => Kind::Same,
            _ => continue,
        };
        hunk.lines.push(Line {
            kind,
            old: (kind != Kind::Added).then_some(old),
            new: (kind != Kind::Removed).then_some(new),
            text: line[1..].trim_end_matches('\r').into(),
            from: if kind == Kind::Removed {
                From::Before(before)
            } else {
                From::After(after)
            },
        });
        if kind != Kind::Added {
            (old, before) = (old + 1, before + 1);
        }
        if kind != Kind::Removed {
            (new, after) = (new + 1, after + 1);
        }
        file.added += usize::from(kind == Kind::Added);
        file.removed += usize::from(kind == Kind::Removed);
    }
    files
}

/// `@@ -12,3 +12,4 @@ fn main() {`
fn hunk(line: &str) -> Option<Hunk> {
    let (places, context) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = places.split_once(" +")?;
    let side = |side: &str| {
        let (start, count) = side.split_once(',').unwrap_or((side, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    Some(Hunk {
        old: side(old)?,
        new: side(new)?,
        context: context.trim().into(),
        lines: Vec::new(),
    })
}

impl ChangedFile {
    /// The folder that it is in, and its name.
    pub fn parts(&self) -> (&str, &str) {
        self.path.rsplit_once('/').unwrap_or(("", &self.path))
    }

    /// Adds what the diff says of the same file once more.
    fn join(&mut self, other: Self) {
        let (after, before) = self.sides();
        let (after, before) = (after.len(), before.len());
        self.status = Status::Modified;
        self.added += other.added;
        self.removed += other.removed;
        self.is_binary |= other.is_binary;
        self.hunks.extend(other.hunks.into_iter().map(|mut hunk| {
            for line in &mut hunk.lines {
                line.from = match line.from {
                    From::After(nth) => From::After(after + nth),
                    From::Before(nth) => From::Before(before + nth),
                    From::Whole(nth) => From::Whole(nth),
                };
            }
            hunk
        }));
    }

    /// The first line after the change `hunk`. One that leaves nothing of a file
    /// says that it is at line 0.
    fn after(hunk: &Hunk) -> usize {
        (hunk.new.0 + hunk.new.1).max(1)
    }

    /// The lines before the change `nth` that stayed as they were: the first of
    /// them, how many, and how much further on they were.
    fn gap(&self, nth: usize) -> (usize, usize, isize) {
        let hunk = &self.hunks[nth];
        let before = nth.checked_sub(1).map(|nth| &self.hunks[nth]);
        let start = before.map_or(1, Self::after);
        let count = hunk.new.0.saturating_sub(start);
        (
            start,
            count,
            hunk.old.0.cast_signed() - hunk.new.0.cast_signed(),
        )
    }

    fn has(&self, searched: &str) -> bool {
        let lines = self.hunks.iter().flat_map(|hunk| &hunk.lines);
        self.path.to_lowercase().contains(searched)
            || lines.into_iter().any(|line| line.has(searched))
    }

    /// Its lines as they are now and as they were, as far as the diff has them.
    pub fn sides(&self) -> (Vec<&str>, Vec<&str>) {
        let side = |gone: Kind| {
            let lines = self.hunks.iter().flat_map(|hunk| &hunk.lines);
            let lines = lines.filter(|line| line.kind != gone);
            lines.map(|line| &*line.text).collect()
        };
        (side(Kind::Removed), side(Kind::Added))
    }

    /// The colours of its lines, and of those of the `whole` file. It takes a
    /// while: not for the window's thread.
    pub fn paint(&self, whole: Option<&[Arc<str>]>, is_dark: bool) -> Paint {
        let language = language_of(&self.path);
        let side =
            |lines: Vec<&str>| colors(&lines.join("\n"), language, is_dark).unwrap_or_default();
        let (after, before) = self.sides();
        Paint {
            after: side(after),
            // Only the lines that went have their colours from here, but those
            // between them say what they are in.
            before: side(before),
            whole: whole.map_or_else(Vec::new, |whole| {
                colors(&whole.join("\n"), language, is_dark).unwrap_or_default()
            }),
        }
    }
}

impl Line {
    fn has(&self, searched: &str) -> bool {
        self.text.to_lowercase().contains(searched)
    }
}

/// What the user did with the files, by their paths.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    folded: HashSet<Arc<str>>,
    /// The gaps that were opened, by the change after them.
    opened: HashSet<(Arc<str>, usize)>,
    /// How many lines show after the last change.
    tails: HashMap<Arc<str>, usize>,
    /// The files that were read whole.
    wholes: HashMap<Arc<str>, Arc<[Arc<str>]>>,
}

impl Reading {
    pub fn is_folded(&self, path: &str) -> bool {
        self.folded.contains(path)
    }

    pub fn fold(&mut self, path: &str, is_folded: bool) {
        if is_folded {
            self.folded.insert(path.into());
        } else {
            self.folded.remove(path);
        }
    }

    pub fn fold_all(&mut self, files: &[ChangedFile]) {
        self.folded = files.iter().map(|file| file.path.clone()).collect();
    }

    pub fn unfold_all(&mut self) {
        self.folded.clear();
    }

    /// Shows the lines before the change `hunk`, once the file was read.
    pub fn open(&mut self, path: &str, hunk: usize) {
        self.opened.insert((path.into(), hunk));
    }

    pub fn show_more(&mut self, path: &str) {
        *self.tails.entry(path.into()).or_default() += MORE;
    }

    pub fn whole(&self, path: &str) -> Option<&Arc<[Arc<str>]>> {
        self.wholes.get(path)
    }

    /// All of the file at `path` is `text`.
    pub fn read(&mut self, path: &str, text: &str) {
        let lines = text.split('\n');
        let lines = lines.map(|line| line.strip_suffix('\r').unwrap_or(line).into());
        self.wholes.insert(path.into(), lines.collect());
    }

    /// The changes were read anew: the files may be others by now, and their
    /// lines have other places.
    pub fn renew(&mut self) {
        self.opened.clear();
        self.tails.clear();
        self.wholes.clear();
    }

    /// What shows of a file that isn't folded.
    pub fn rows(&self, file: &ChangedFile) -> Vec<Row> {
        if file.is_binary {
            return vec![Row::Note("Binary file — no line changes to show.")];
        }
        let Some(last) = file.hunks.last() else {
            let note = if file.status == Status::Renamed {
                "Renamed, with no changes inside."
            } else {
                "No line changes."
            };
            return vec![Row::Note(note)];
        };
        let whole = self.wholes.get(&file.path);
        let same = |new: usize, on: isize, lines: &[Arc<str>]| {
            Row::Line(Line {
                kind: Kind::Same,
                old: new.checked_add_signed(on),
                new: Some(new),
                text: lines.get(new - 1).cloned().unwrap_or_default(),
                from: From::Whole(new - 1),
            })
        };
        let mut rows = Vec::new();
        for (nth, hunk) in file.hunks.iter().enumerate() {
            let (start, count, on) = file.gap(nth);
            let opened = whole.filter(|_| self.opened.contains(&(file.path.clone(), nth)));
            match opened {
                Some(lines) => rows.extend((start..start + count).map(|new| same(new, on, lines))),
                None if count > 0 => rows.push(Row::Gap {
                    hunk: nth,
                    count,
                    context: hunk.context.clone(),
                }),
                None => {}
            }
            rows.extend(hunk.lines.iter().cloned().map(Row::Line));
        }
        let start = ChangedFile::after(last);
        let on = (last.old.0 + last.old.1).cast_signed() - start.cast_signed();
        let tail = self.tails.get(&file.path).copied().unwrap_or(0);
        let left = whole.map(|lines| {
            let ends = lines.last().is_some_and(|line| line.is_empty());
            (lines.len() + 1).saturating_sub(start + usize::from(ends))
        });
        if let (Some(lines), Some(left)) = (whole, left) {
            let shown = start..start + tail.min(left);
            rows.extend(shown.map(|new| same(new, on, lines)));
        }
        let can_go_on = matches!(file.status, Status::Modified | Status::Renamed);
        if can_go_on && left.is_none_or(|left| tail < left) {
            rows.push(Row::More);
        }
        rows
    }
}

/// The files that have what is searched for in their name or their lines, by
/// their places, and in how many lines it is.
pub fn search(files: &[ChangedFile], query: &str) -> (Vec<usize>, usize) {
    if query.is_empty() {
        return ((0..files.len()).collect(), 0);
    }
    let searched = query.to_lowercase();
    let found = files.iter().enumerate();
    let found = found.filter(|(_, file)| file.has(&searched));
    let found: Vec<_> = found.map(|(nth, _)| nth).collect();
    let lines = found.iter().flat_map(|nth| &files[*nth].hunks);
    let lines = lines.flat_map(|hunk| &hunk.lines);
    let count = lines.filter(|line| line.has(&searched)).count();
    (found, count)
}

/// Where `query` is in `text`, in bytes, whatever its case.
pub fn marks(text: &str, query: &str) -> Vec<(usize, usize)> {
    let searched: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if searched.is_empty() {
        return Vec::new();
    }
    // Each lower letter with the letter that it is of.
    let letters = text.char_indices().flat_map(|(at, letter)| {
        let end = at + letter.len_utf8();
        letter.to_lowercase().map(move |lower| (lower, at, end))
    });
    let letters: Vec<_> = letters.collect();
    let mut marks: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at + searched.len() <= letters.len() {
        let here = &letters[at..at + searched.len()];
        let is_here = here
            .iter()
            .zip(&searched)
            .all(|((one, ..), other)| one == other);
        if is_here {
            marks.push((here[0].1, here[here.len() - 1].2));
            at += searched.len();
        } else {
            at += 1;
        }
    }
    marks
}

/// How many letters wide a line of code is, at least.
pub fn columns(line: &str) -> usize {
    line.chars().fold(0, |at, letter| match letter {
        '\t' => at / 4 * 4 + 4,
        // Those of eastern scripts, and pictures, take two.
        '\u{1100}'.. => at + 2,
        _ => at + 1,
    })
}

/// `1,234`
pub fn counted(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (nth, digit) in digits.chars().enumerate() {
        if nth > 0 && (digits.len() - nth).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// What was found: `12 lines in 3 files`.
pub fn found(lines: usize, files: usize) -> String {
    if lines == 0 {
        return "No match".to_owned();
    }
    let one = |count: usize, what: &str| {
        if count == 1 {
            what.to_owned()
        } else {
            format!("{what}s")
        }
    };
    let (line, file) = (one(lines, "line"), one(files, "file"));
    format!("{} {line} in {files} {file}", counted(lines))
}

/// Of a gap: `12 unmodified lines`.
pub fn unmodified(count: usize) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{} unmodified line{s}", counted(count))
}

/// Says how many new files aren't shown.
pub fn left_out(count: usize) -> Option<String> {
    let isnt = if count == 1 {
        "file isn't"
    } else {
        "files aren't"
    };
    (count > 0).then(|| format!("{} more new {isnt} shown here.", counted(count)))
}

/// The icon of a file, by its name (`fileIcon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FileLook {
    Note,
    Page,
    Picture,
    Code,
    Settings,
    Text,
}

pub fn look_of(path: &str) -> FileLook {
    let name = path.to_lowercase();
    let name = name.rsplit('/').next().unwrap_or_default();
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    match ending {
        "md" | "mdx" | "txt" => FileLook::Note,
        "html" | "htm" | "svg" => FileLook::Page,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "avif" => FileLook::Picture,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "rs" | "go" | "py" | "rb" | "swift"
        | "kt" | "java" | "c" | "cc" | "cpp" | "h" | "hpp" | "cs" | "php" | "css" | "scss"
        | "less" | "vue" | "svelte" | "sh" | "sql" => FileLook::Code,
        "json" | "toml" | "yaml" | "yml" | "lock" | "ini" | "env" | "gitignore" => {
            FileLook::Settings
        }
        _ => FileLook::Text,
    }
}
