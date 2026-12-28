//! Code in the colours of its language.

use fleetify_content::code;

/// A part of a line that looks alike.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CodeRun {
    pub text: String,
    /// `0xrrggbb`, or nothing where the language isn't known.
    pub color: Option<u32>,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_underlined: bool,
    pub is_struck: bool,
}

/// The lines of `text` in `language`. It takes a while: not for the main thread.
#[uniffi::export]
pub fn color_code(text: &str, language: &str, is_dark: bool) -> Vec<Vec<CodeRun>> {
    let found = code::colors(text, language, is_dark).unwrap_or_default();
    code_lines(text.split('\n'), &found)
}

/// `lines` in the colours that were `found` for them.
pub fn code_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
    found: &[Vec<code::Stretch>],
) -> Vec<Vec<CodeRun>> {
    let mut found = found.iter();
    let run = |text: &str, stretch: Option<&code::Stretch>| CodeRun {
        text: text.to_owned(),
        color: stretch.map(|stretch| stretch.color),
        is_bold: stretch.is_some_and(|stretch| stretch.is_bold),
        is_italic: stretch.is_some_and(|stretch| stretch.is_italic),
        is_underlined: stretch.is_some_and(|stretch| stretch.is_underlined),
        is_struck: stretch.is_some_and(|stretch| stretch.is_struck),
    };
    let lines = lines.map(|line| {
        let mut runs = Vec::new();
        let mut start = 0;
        for stretch in found.next().into_iter().flatten() {
            let Some(part) = line.get(start..stretch.end) else {
                break;
            };
            runs.push(run(part, Some(stretch)));
            start = stretch.end;
        }
        if start < line.len() {
            runs.push(run(&line[start..], None));
        }
        runs
    });
    lines.collect()
}

/// The language of the file at `path`, by its name.
#[uniffi::export]
pub fn code_language(path: &str) -> String {
    code::language_of(path).to_owned()
}
