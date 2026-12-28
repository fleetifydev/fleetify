//! Where a grammar puts rules into others: `L:meta.tag -meta.attribute`.

use super::theme::is_in;

pub(super) enum Matcher {
    /// These names, from the outside in, with others between them.
    Names(Vec<String>),
    Not(Option<Box<Matcher>>),
    All(Vec<Matcher>),
    Any(Vec<Matcher>),
}

/// A selector, and whether what it is for comes before the rules there.
pub(super) struct Selector {
    pub matcher: Matcher,
    pub priority: i8,
}

struct Words<'a> {
    rest: &'a str,
    word: Option<&'a str>,
}

impl<'a> Words<'a> {
    fn next(&mut self) {
        let is_part = |letter: char| letter.is_alphanumeric() || "_.:".contains(letter);
        loop {
            let Some(first) = self.rest.chars().next() else {
                self.word = None;
                return;
            };
            let is_side = self.rest.starts_with("L:") || self.rest.starts_with("R:");
            let long = if is_side {
                2
            } else if is_part(first) {
                let end = self
                    .rest
                    .find(|letter: char| !is_part(letter) && letter != '-');
                end.unwrap_or(self.rest.len())
            } else if ",|-()".contains(first) {
                1
            } else {
                self.rest = &self.rest[first.len_utf8()..];
                continue;
            };
            let (word, rest) = self.rest.split_at(long);
            (self.word, self.rest) = (Some(word), rest);
            return;
        }
    }

    fn name(&self) -> Option<&'a str> {
        self.word
            .filter(|word| !matches!(*word, "," | "|" | "-" | "(" | ")"))
    }

    fn operand(&mut self) -> Option<Matcher> {
        match self.word? {
            "-" => {
                self.next();
                Some(Matcher::Not(self.operand().map(Box::new)))
            }
            "(" => {
                self.next();
                let inside = self.inside();
                if self.word == Some(")") {
                    self.next();
                }
                Some(inside)
            }
            _ => {
                let mut names = Vec::new();
                while let Some(name) = self.name() {
                    names.push(name.to_owned());
                    self.next();
                }
                (!names.is_empty()).then_some(Matcher::Names(names))
            }
        }
    }

    fn all(&mut self) -> Matcher {
        Matcher::All(std::iter::from_fn(|| self.operand()).collect())
    }

    fn inside(&mut self) -> Matcher {
        let mut any = Vec::new();
        while self.word.is_some_and(|word| word != ")") {
            any.push(self.all());
            while matches!(self.word, Some("|" | ",")) {
                self.next();
            }
        }
        Matcher::Any(any)
    }
}

pub(super) fn selectors(text: &str) -> Vec<Selector> {
    let mut words = Words {
        rest: text,
        word: None,
    };
    words.next();
    let mut selectors = Vec::new();
    while let Some(word) = words.word {
        let priority = match word {
            "L:" => -1,
            "R:" => 1,
            _ => 0,
        };
        if priority != 0 {
            words.next();
        }
        selectors.push(Selector {
            matcher: words.all(),
            priority,
        });
        if words.word != Some(",") {
            break;
        }
        words.next();
    }
    selectors
}

impl Matcher {
    /// `scopes` from the outside in.
    pub fn matches(&self, scopes: &[&str]) -> bool {
        match self {
            Self::Names(names) => {
                let mut scopes = scopes.iter();
                names
                    .iter()
                    .all(|name| scopes.any(|scope| is_in(scope, name)))
            }
            Self::Not(inside) => inside
                .as_ref()
                .is_some_and(|inside| !inside.matches(scopes)),
            Self::All(all) => all.iter().all(|one| one.matches(scopes)),
            Self::Any(any) => any.iter().any(|one| one.matches(scopes)),
        }
    }
}
