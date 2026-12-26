//! Names of sessions and folders in a text, after an "@".

use std::collections::HashSet;
use std::ops::Range;

/// The names a mention may be of, the longest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mentions(Vec<String>);

impl Mentions {
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut seen = HashSet::new();
        let mut names: Vec<_> = names
            .into_iter()
            .map(str::trim)
            .filter(|name| !name.is_empty() && seen.insert(name.to_lowercase()))
            .map(str::to_owned)
            .collect();
        names.sort_by_key(|name| std::cmp::Reverse(name.encode_utf16().count()));
        Self(names)
    }

    /// Where `text` mentions something, each "@" with its name: a known one,
    /// which may hold spaces, else one word.
    pub fn of(&self, text: &str) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(at) = text[from..].find('@').map(|at| from + at) {
            let rest = &text[at + 1..];
            let len = self.known(rest).unwrap_or_else(|| word(rest));
            from = at + 1 + len;
            if len > 0 {
                found.push(at..from);
            }
        }
        found
    }

    /// How long the known name is that `rest` starts with. It ends where a
    /// word does.
    fn known(&self, rest: &str) -> Option<usize> {
        self.0.iter().find_map(|name| {
            let count = name.chars().count();
            let end = rest
                .char_indices()
                .nth(count)
                .map_or(rest.len(), |(at, _)| at);
            let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
            let fits = rest[..end].to_lowercase() == name.to_lowercase()
                && !rest[end..].starts_with(is_word);
            fits.then_some(end)
        })
    }
}

/// Where `text` mentions one of `names`, each with its "@", for a wash behind it.
pub fn marked(text: &str, names: &[String]) -> Vec<Range<usize>> {
    if !text.contains('@') {
        return Vec::new();
    }
    let known = |at: &Range<usize>| {
        let name = text[at.start + 1..at.end].trim_end_matches(['.', ',', '!', '?', ':', ';']);
        names.iter().any(|known| known == name)
    };
    let mentions = Mentions::new(names.iter().map(String::as_str));
    mentions.of(text).into_iter().filter(known).collect()
}

/// How long the word is that `text` starts with.
fn word(text: &str) -> usize {
    let ends = |c: char| c.is_whitespace() || ".,!?;:'\")]>".contains(c);
    text.find(ends).unwrap_or(text.len())
}
