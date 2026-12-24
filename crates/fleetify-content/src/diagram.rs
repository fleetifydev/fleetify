//! Diagrams drawn with characters: a code block with no language, whose
//! arrows and box lines stand out when it is shown.

use std::ops::Range;

use crate::regex;

/// What a part of a diagram's line is, which decides its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Text,
    /// An arrow or a box line.
    Connector,
    /// A word in capitals, such as a state's name.
    State,
}

const CONNECTORS: &str = "[→←↑↓↔⟶⟵⇒⇐⇄➜➝▸◂▶◀▼▲▾▴▿▵‣│─━┃┌┐└┘├┤┬┴┼╮╯╰╭╱╲]";

/// Whether a code block is a diagram: it names no real language, and has two
/// connectors or more, which code hardly ever does.
pub fn is_diagram(language: &str, text: &str) -> bool {
    let plain = [
        "",
        "text",
        "txt",
        "plain",
        "plaintext",
        "diagram",
        "flow",
        "ascii",
    ];
    plain.contains(&language.to_lowercase().as_str())
        && regex!(CONNECTORS).find_iter(text).nth(1).is_some()
}

/// The parts of a diagram's line, in order.
pub fn parts(line: &str) -> Vec<(Range<usize>, Part)> {
    let mut parts = Vec::new();
    let mut from = 0;
    let runs = regex!(concat!("[→←↑↓↔⟶⟵⇒⇐⇄➜➝▸◂▶◀▼▲▾▴▿▵‣│─━┃┌┐└┘├┤┬┴┼╮╯╰╭╱╲]", "+"));
    for run in runs.find_iter(line) {
        words(line, from..run.start(), &mut parts);
        parts.push((run.range(), Part::Connector));
        from = run.end();
    }
    words(line, from..line.len(), &mut parts);
    parts
}

/// Splits the text between two connectors at its words in capitals. A word is
/// bounded as in the renderer, whose boundaries know ASCII letters only: `Ç`
/// inside one is a capital, but beside a space it bounds nothing.
fn words(line: &str, range: Range<usize>, parts: &mut Vec<(Range<usize>, Part)>) {
    let mut from = range.start;
    let capitals = regex!(r"(?-u:\b)[A-ZÇĞİÖŞÜ]{3,}(?-u:\b)");
    for word in capitals.find_iter(&line[range.clone()]) {
        let word = range.start + word.start()..range.start + word.end();
        if from < word.start {
            parts.push((from..word.start, Part::Text));
        }
        from = word.end;
        parts.push((word, Part::State));
    }
    if from < range.end {
        parts.push((from..range.end, Part::Text));
    }
}
