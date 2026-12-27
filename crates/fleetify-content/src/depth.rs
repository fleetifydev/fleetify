//! How deep a text nests, before it is parsed. The parser and what draws its
//! tree call themselves once per level: a page an agent copied with a few
//! thousand `>` in a row would end the app.

use std::ops::Range;

use markdown::mdast::Node;
use markdown::to_mdast;

use crate::markdown::parse_options;

/// The most lists and quotes in one another.
const CONTAINERS: usize = 50;
/// The most characters in one paragraph that may open emphasis, each of which
/// can nest.
const EMPHASIS: usize = 400;

/// Whether `text` may nest deeper than anyone writes.
pub(crate) fn is_too_deep(text: &str) -> bool {
    text.lines().any(|line| containers(line).0 > CONTAINERS)
        || has_deep_emphasis(text) && has_deep_emphasis(&without_code(text))
}

/// `text` without its code blocks, in which nothing is emphasis. It is parsed
/// for them without any, the one thing in it that may still nest deep.
fn without_code(text: &str) -> String {
    let mut options = parse_options();
    options.constructs.attention = false;
    options.constructs.gfm_strikethrough = false;
    let mut blocks = Vec::new();
    if let Ok(root) = to_mdast(text, &options) {
        code_blocks(&root, &mut blocks);
    }
    let mut rest = String::with_capacity(text.len());
    let mut from = 0;
    for block in blocks {
        rest.push_str(&text[from..block.start]);
        from = block.end;
    }
    rest.push_str(&text[from..]);
    rest
}

/// Where the code blocks in `node` are, in their order.
fn code_blocks(node: &Node, blocks: &mut Vec<Range<usize>>) {
    if let (Node::Code(_), Some(place)) = (node, node.position()) {
        blocks.push(place.start.offset..place.end.offset);
    }
    for child in node.children().into_iter().flatten() {
        code_blocks(child, blocks);
    }
}

fn has_deep_emphasis(text: &str) -> bool {
    let mut openers = 0;
    for line in text.lines() {
        let (containers, rest) = containers(line);
        // Emphasis ends with its paragraph, item or table row.
        if containers > 0 || rest.is_empty() || rest.starts_with('|') {
            openers = 0;
        }
        openers += self::openers(rest);
        if openers > EMPHASIS {
            return true;
        }
    }
    false
}

/// How many lists and quotes a line may be in, by the marks it starts with,
/// and what follows them.
fn containers(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    loop {
        let inner = rest.trim_start_matches([' ', '\t']);
        let Some(after) = after_mark(inner) else {
            return (depth, inner);
        };
        // Two columns are the least that puts an item into another.
        let indent = &rest[..rest.len() - inner.len()];
        let columns: usize = indent.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
        depth += 1 + columns / 2;
        rest = after;
    }
}

/// What follows the mark of a quote, a list's item or a footnote at the start
/// of `text`.
fn after_mark(text: &str) -> Option<&str> {
    if let Some(quote) = text.strip_prefix('>') {
        return Some(quote);
    }
    if let Some(note) = text.strip_prefix("[^") {
        return note.split_once("]:").map(|(_, after)| after);
    }
    let digits = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let after = match digits.len() == text.len() {
        true => text.strip_prefix(['-', '*', '+']),
        false => digits.strip_prefix(['.', ')']),
    }?;
    (after.is_empty() || after.starts_with([' ', '\t'])).then_some(after)
}

/// How many characters of `text` may open emphasis: what comes after them is
/// no space, and what comes before isn't a word they would close.
fn openers(text: &str) -> usize {
    let mut count = 0;
    let mut before = ' ';
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = rest.trim_start_matches(c);
        let run = rest.len() - after.len();
        if matches!(c, '*' | '_' | '~') {
            let opens = after.chars().next().is_some_and(|c| !c.is_whitespace());
            if opens && !before.is_alphanumeric() {
                count += run;
            }
        }
        before = c;
        rest = after;
    }
    count
}
