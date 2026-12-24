//! Shell commands, in words where they are common ones.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::{file_name, first_line, pretty_pattern, Line};
use crate::js;

/// `source`, with JavaScript's `\b`: it knows ASCII's letters only.
pub(super) fn pattern(source: &str) -> Regex {
    Regex::new(&source.replace(r"\b", r"(?-u:\b)")).expect("the pattern is well formed")
}

/// A command without the shell an agent runs it in: `bash -lc "ls"` is `ls`.
pub fn without_wrapper(command: &str) -> &str {
    static WRAPPED: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        ["'", "\""].map(|quote| {
            pattern(&format!(
                r"^(?:/(?:bin|usr/bin)/)?(?:bash|zsh|sh|dash)\s+-[lic]+\s+{quote}((?s:.)+){quote}\s*$"
            ))
        })
    });
    let inside = WRAPPED.iter().find_map(|wrapped| wrapped.captures(command));
    inside
        .and_then(|found| found.get(1))
        .map_or(command, |inside| js::trim(inside.as_str()))
}

/// `text` without the long start of the paths in Fleetify's own folders.
pub fn shorten_paths(text: &str) -> String {
    static WORKTREE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)(^|\s)\S*?/\.fleetify-worktrees/[0-9a-f-]{8,}/"));
    static CLONE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)(^|\s)\S*?/clones/[^/\s]+/[^/\s]+/[^/\s]+/"));
    let text = WORKTREE.replace_all(text, "$1");
    CLONE.replace_all(&text, "$1").into_owned()
}

/// The command to show of what a tool ran: its first line, without the shell
/// and the folder around it.
pub fn command_line(raw: &str) -> String {
    static INTO: LazyLock<Regex> = LazyLock::new(|| pattern(r"^cd\s+[^\s&;]+\s*&&\s*"));
    let command = shorten_paths(without_wrapper(raw));
    INTO.replace(js::trim(first_line(&command)), "")
        .into_owned()
}

/// Reads a command and says what it does, in the words of what it found.
type Reading = fn(&Captures<'_>) -> Line;

fn found<'a>(found: &'a Captures<'_>, nth: usize) -> &'a str {
    found.get(nth).map_or("", |part| part.as_str())
}

/// The commands there are words for. The first that fits counts.
static KNOWN: LazyLock<Vec<(Regex, Reading)>> = LazyLock::new(|| {
    let known: [(&str, Reading); 26] = [
        (
            r"(?:^|&&\s*|;\s*)(?:python\s+-m\s+)?pip\s+install\s+(-U\s+|--upgrade\s+|-e\s+)?([^\s|;]+)",
            |is| match found(is, 2) {
                "." => Line::on("Installed", "the package (editable)"),
                package => Line::mono("Installed", package),
            },
        ),
        (r"(?:^|&&\s*|;\s*)(?:npm|pnpm|bun|yarn)\s+install\b", |_| {
            Line::on("Installed", "dependencies")
        }),
        (r"(?:^|&&\s*|;\s*)cargo\s+(?:build|install)\b", |_| {
            Line::on("Built", "the Rust project")
        }),
        (
            r"(?:^|&&\s*|;\s*)go\s+(?:build|install|mod\s+tidy)\b",
            |_| Line::on("Built", "the Go project"),
        ),
        (r"lsof\s+-iTCP:([0-9]+)", |is| {
            Line::mono("Checked port", found(is, 1))
        }),
        (r#"curl\s+[^|]*?https?://([^\s/'"]+)(/[^\s|'"]*)?"#, |is| {
            let page = format!("{}{}", found(is, 1), found(is, 2));
            Line::mono("Requested", js::head(&page, 80))
        }),
        (r"git\s+diff\b.*\|\s*wc\s+-l", |_| {
            Line::on("Counted", "diff lines")
        }),
        (r"git\s+diff\s+([^\s|;]+)", |is| {
            Line::mono("Diffed", found(is, 1))
        }),
        (r"^git\s+status\b", |_| Line::on("Checked", "git status")),
        (r"^git\s+log\b", |_| Line::on("Read", "the git log")),
        (r"^git\s+commit\b", |_| Line::on("Committed", "changes")),
        (r"^git\s+push\b", |_| Line::on("Pushed", "to the remote")),
        (r"^cat\s+([^\s|;]+)", |is| {
            Line::on("Viewed", file_name(found(is, 1)))
        }),
        (r"^head\s+-n?\s*([0-9]+)\s+([^\s|;]+)", |is| {
            let verb = format!("Read the first {} lines of", found(is, 1));
            Line::on(verb, file_name(found(is, 2)))
        }),
        (r"^tail\s+-n?\s*([0-9]+)\s+([^\s|;]+)", |is| {
            let verb = format!("Read the last {} lines of", found(is, 1));
            Line::on(verb, file_name(found(is, 2)))
        }),
        (r#"sed\s+-n\s+['"]?([0-9,]+)p['"]?\s+([^\s|;]+)"#, |is| {
            let verb = format!("Read lines {} of", found(is, 1).replacen(',', "–", 1));
            Line::on(verb, file_name(found(is, 2)))
        }),
        (r"^ls\s+(?:-[A-Za-z]+\s+)*([^\s|;]*)", |is| {
            match found(is, 1) {
                "" => Line::on("Listed", "the folder"),
                folder => Line::mono("Listed", folder),
            }
        }),
        (
            r#"(?:^|&&\s*)(?:rg|grep)\s+(?:-[A-Za-z]+\s+)*['"]([^'"]+)['"]"#,
            |is| Line::mono("Searched for", pretty_pattern(found(is, 1))),
        ),
        (r#"^find\s+(\S+).*?-name\s+['"]?([^'"\s]+)"#, |is| {
            Line::mono("Found", found(is, 2))
        }),
        (r"docker\s+ps\b", |_| Line::on("Listed", "containers")),
        (r"docker\s+inspect\b", |_| {
            Line::on("Inspected", "a container")
        }),
        (r"docker\s+(?:build|compose\s+up|run)\b", |_| {
            Line::on("Ran", "docker")
        }),
        (r"python3?\s+-c\s+", |_| Line::on("Ran", "a Python snippet")),
        (r#"python3?\s+-?\s*<<\s*['"]?[0-9A-Za-z_]+"#, |_| {
            Line::on("Ran", "a Python snippet")
        }),
        // After what only sets the stage: the command itself.
        (r"\.\s+\.?\s*venv/bin/activate\s*&&\s*(.+)", |is| {
            described(js::trim(found(is, 1))).unwrap_or_default()
        }),
        (r"^cd\s+[^\s&;]+\s*&&\s*(.+)", |is| {
            described(js::trim(found(is, 1))).unwrap_or_default()
        }),
    ];
    known
        .into_iter()
        .map(|(source, reading)| (pattern(source), reading))
        .collect()
});

/// What a command does, where there are words for it.
pub(super) fn described(command: &str) -> Option<Line> {
    static GAPS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+"));
    let command = GAPS.replace_all(js::trim(command), " ");
    let (known, reading) = KNOWN.iter().find(|(known, _)| known.is_match(&command))?;
    let line = reading(&known.captures(&command)?);
    (!line.verb.is_empty()).then_some(line)
}
