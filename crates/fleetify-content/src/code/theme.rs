//! The colours of a TextMate theme, by the names of the scopes that a word is
//! in.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use serde::Deserialize;

/// How a word looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Style {
    pub color: u32,
    pub font: u8,
}

pub(super) const ITALIC: u8 = 1;
pub(super) const BOLD: u8 = 2;
pub(super) const UNDERLINE: u8 = 4;
pub(super) const STRUCK: u8 = 8;

/// A theme as its file has it.
#[derive(Deserialize)]
pub(super) struct Theme {
    foreground: String,
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
pub(super) struct Rule {
    scope: Vec<String>,
    foreground: Option<String>,
    #[serde(rename = "fontStyle")]
    font: Option<String>,
}

impl Theme {
    pub fn new(foreground: &str, rules: Vec<Rule>) -> Self {
        Self {
            foreground: foreground.to_owned(),
            rules,
        }
    }
}

impl Rule {
    pub fn new(scopes: &[&str], color: Option<&str>, font: Option<&str>) -> Self {
        Self {
            scope: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            foreground: color.map(str::to_owned),
            font: font.map(str::to_owned),
        }
    }
}

/// What a rule says for one of its scopes.
struct Selector {
    /// `string.regexp`
    scope: String,
    /// What that is to be in, the closest first.
    parents: Vec<String>,
    color: Option<u32>,
    font: Option<u8>,
}

/// What a scope's name comes to, if what it is in matches too.
struct Candidate {
    depth: usize,
    parents: Vec<String>,
    color: Option<u32>,
    font: Option<u8>,
}

/// The scopes that a word is in, the innermost first.
pub(super) struct Scopes {
    pub name: Rc<str>,
    pub style: Style,
    pub parent: Option<Rc<Scopes>>,
}

/// Finds the look of scopes.
pub(super) struct Painter {
    usual: Style,
    selectors: Vec<Selector>,
    known: HashMap<Rc<str>, Rc<[Candidate]>>,
}

fn color(hex: &str) -> Option<u32> {
    u32::from_str_radix(hex.get(1..7)?, 16).ok()
}

/// Whether `name` is `scope`, or one of those under it.
pub(super) fn is_in(name: &str, scope: &str) -> bool {
    name.strip_prefix(scope)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Painter {
    pub fn new(theme: &Theme) -> Self {
        let mut selectors = Vec::new();
        for rule in &theme.rules {
            let of = |style: &str| {
                style.split(' ').fold(0, |font, word| {
                    font | match word {
                        "italic" => ITALIC,
                        "bold" => BOLD,
                        "underline" => UNDERLINE,
                        "strikethrough" => STRUCK,
                        _ => 0,
                    }
                })
            };
            for scope in &rule.scope {
                let mut parts = scope.split_whitespace().rev().map(str::to_owned);
                let Some(scope) = parts.next() else {
                    continue;
                };
                selectors.push(Selector {
                    scope,
                    parents: parts.collect(),
                    color: rule.foreground.as_deref().and_then(color),
                    font: rule.font.as_deref().map(of),
                });
            }
        }
        // A rule that is further inside counts more, and of two alike the later.
        selectors.sort_by_key(|selector| depth(&selector.scope));
        Self {
            usual: Style {
                color: color(&theme.foreground).unwrap_or(0),
                font: 0,
            },
            selectors,
            known: HashMap::new(),
        }
    }

    /// `scopes` with those of `names` inside of them.
    pub fn enter(
        &mut self,
        scopes: Option<&Rc<Scopes>>,
        names: Option<&str>,
    ) -> Option<Rc<Scopes>> {
        let mut inside = scopes.cloned();
        for name in names.unwrap_or_default().split(' ') {
            if name.is_empty() {
                continue;
            }
            let name: Rc<str> = name.into();
            let before = inside.as_ref().map_or(self.usual, |scopes| scopes.style);
            let style = self.style(&name, inside.as_ref(), before);
            inside = Some(Rc::new(Scopes {
                name,
                style,
                parent: inside,
            }));
        }
        inside
    }

    pub fn usual(&self) -> Style {
        self.usual
    }

    fn style(&mut self, name: &Rc<str>, around: Option<&Rc<Scopes>>, before: Style) -> Style {
        let candidates = match self.known.get(name) {
            Some(known) => known.clone(),
            None => {
                let found: Rc<[Candidate]> = self.candidates(name).into();
                self.known.insert(name.clone(), found.clone());
                found
            }
        };
        let matching = candidates
            .iter()
            .find(|candidate| has_parents(around, &candidate.parents));
        matching.map_or(before, |found| Style {
            color: found.color.unwrap_or(before.color),
            font: found.font.unwrap_or(before.font),
        })
    }

    /// What `name` can come to, the most special first.
    fn candidates(&self, name: &str) -> Vec<Candidate> {
        let mut candidates: Vec<Candidate> = Vec::new();
        for selector in &self.selectors {
            if !is_in(name, &selector.scope) {
                continue;
            }
            let depth = depth(&selector.scope);
            let same = candidates
                .iter_mut()
                .find(|candidate| candidate.parents == selector.parents);
            if let Some(same) = same {
                same.depth = depth;
                same.color = selector.color.or(same.color);
                same.font = selector.font.or(same.font);
                continue;
            }
            candidates.push(Candidate {
                depth,
                parents: selector.parents.clone(),
                color: selector.color,
                font: selector.font,
            });
        }
        // One that needs something around it has the rest from those that don't.
        let plain = |least: usize| {
            let plain = self.selectors.iter().filter(move |selector| {
                selector.parents.is_empty()
                    && depth(&selector.scope) <= least
                    && is_in(name, &selector.scope)
            });
            plain.fold((None, None), |(color, font), selector| {
                (selector.color.or(color), selector.font.or(font))
            })
        };
        for candidate in &mut candidates {
            let (color, font) = plain(candidate.depth);
            candidate.color = candidate.color.or(color);
            candidate.font = candidate.font.or(font);
        }
        candidates.sort_by(more_special);
        candidates
    }
}

fn depth(scope: &str) -> usize {
    scope.split('.').count()
}

fn more_special(one: &Candidate, other: &Candidate) -> Ordering {
    let by_depth = other.depth.cmp(&one.depth);
    let mut order = by_depth;
    for (one, other) in one.parents.iter().zip(&other.parents) {
        order = order.then(other.len().cmp(&one.len()));
    }
    order.then(other.parents.len().cmp(&one.parents.len()))
}

/// Whether `parents` are around, in that order.
fn has_parents(mut around: Option<&Rc<Scopes>>, parents: &[String]) -> bool {
    for parent in parents {
        loop {
            let Some(scopes) = around else {
                return false;
            };
            around = scopes.parent.as_ref();
            if is_in(&scopes.name, parent) {
                break;
            }
        }
    }
    true
}
