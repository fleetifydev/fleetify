//! Tables the parser misses. markdown-rs 1.0 doesn't look for a table on a line
//! that starts with a mark of another kind of block, so a row such as
//! `` `name` | value `` ends its table, and as a head starts none. The renderer's
//! parser reads both, and so does this one once such a row starts with a `|`.
//! The text of anything but a table never changes.

use std::collections::HashSet;

use markdown::mdast::Node;

use crate::regex;

/// The marks that keep a row from being seen as one.
const MARKS: [char; 6] = ['`', '*', '_', '~', '$', '#'];

/// What `parse` makes of `text`, with the rows it misses.
pub(crate) fn parse_with_rows(text: &str, parse: impl Fn(&str) -> Vec<Node>) -> Vec<Node> {
    let mut nodes = parse(text);
    let mut missed = Vec::new();
    find(text, &nodes, &mut missed);
    while !missed.is_empty() {
        let marked = parse(&with_bars(text, &missed));
        // One that is still no row, in a list's text for one, stays as it was.
        let mut rows = HashSet::new();
        starts_of_rows(&marked, &mut rows);
        let all = missed.len();
        let mut bars = 0..;
        missed.retain(|at| bars.next().is_some_and(|bar| rows.contains(&(at + bar))));
        if missed.len() == all {
            nodes = marked;
            break;
        }
    }
    nodes
}

fn starts_of_rows(nodes: &[Node], starts: &mut HashSet<usize>) {
    for node in nodes {
        if let (Node::TableRow(_), Some(place)) = (node, node.position()) {
            starts.insert(place.start.offset);
        }
        starts_of_rows(node.children().map_or(&[], Vec::as_slice), starts);
    }
}

/// `text` with a `|` at each of these places.
fn with_bars(text: &str, places: &[usize]) -> String {
    let mut out = String::with_capacity(text.len() + places.len());
    let mut from = 0;
    for &at in places {
        out.push_str(&text[from..at]);
        out.push('|');
        from = at;
    }
    out.push_str(&text[from..]);
    out
}

/// The places in `text` of the rows that ended up in a paragraph, or in a
/// heading when a line of dashes follows them.
fn find(text: &str, nodes: &[Node], missed: &mut Vec<usize>) {
    let mut table_ends = None;
    for node in nodes {
        let place = node.position();
        let underlined = place.is_some_and(|place| place.end.line > place.start.line);
        let lines = match node {
            Node::Paragraph(_) => place,
            Node::Heading(_) if underlined => place,
            _ => None,
        };
        if let Some(place) = lines {
            let follows = table_ends.is_some_and(|line| line + 1 == place.start.line);
            let lines = place.start.offset..place.end.offset;
            rows(text, lines, follows, missed);
        } else {
            find(text, node.children().map_or(&[], Vec::as_slice), missed);
        }
        table_ends = match (node, place) {
            (Node::Table(_), Some(place)) => Some(place.end.line),
            _ => None,
        };
    }
}

/// Looks through a paragraph's lines. From the head of a table on, or from the
/// start when the paragraph follows a table's last row, they are all rows.
fn rows(text: &str, lines: std::ops::Range<usize>, follows: bool, missed: &mut Vec<usize>) {
    let mut at = lines.start;
    let mut in_table = follows;
    let mut lines = text[lines].split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        in_table = in_table || lines.peek().is_some_and(|next| heads(line, next));
        // The indent, and the marks of the quote the paragraph is in.
        let row = line.trim_start_matches([' ', '\t', '>']);
        if in_table && row.starts_with(MARKS) {
            missed.push(at + line.len() - row.len());
        }
        at += line.len();
    }
}

/// Whether `line` is the head of a table: the next one is dashes, with as many
/// cells.
fn heads(line: &str, next: &str) -> bool {
    let next = next.trim_start_matches([' ', '\t', '>']).trim_end();
    next.contains('|')
        && regex!(r"^\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?$").is_match(next)
        && cells(line) == cells(next)
}

fn cells(row: &str) -> usize {
    let row = row.trim();
    let row = row.strip_prefix('|').unwrap_or(row);
    let mut cells = 1;
    let mut escaped = false;
    let mut last = ' ';
    for c in row.chars() {
        if c == '|' && !escaped {
            cells += 1;
        }
        escaped = c == '\\' && !escaped;
        last = c;
    }
    // One at the end closes the last cell.
    if last == '|' && !row.ends_with("\\|") {
        cells -= 1;
    }
    cells
}
