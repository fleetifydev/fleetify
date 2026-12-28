//! The rules of a language's TextMate grammar, made ready as they are needed.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock};

use fancy_regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use super::selector::{selectors, Matcher};
use super::Library;

/// How often a pattern may try again before it is given up.
const TRIES: usize = 200_000;

pub(super) type RuleId = usize;

/// What a match of a pattern found: all of it first, then its groups.
pub(super) type Groups = Vec<Option<(usize, usize)>>;

/// A pattern, with where the text or what was found before may have to end.
pub(super) struct Pattern {
    /// By whether `\A` and `\G` can match here.
    made: [OnceLock<Option<Regex>>; 4],
    source: String,
    has_start: bool,
    pub has_here: bool,
}

impl Pattern {
    pub fn new(source: &str) -> Self {
        // A line has its end in it, which isn't the end of the text.
        let source = source.replace(r"\z", r"$(?!\n)(?<!\n)");
        Self {
            made: Default::default(),
            has_start: source.contains(r"\A"),
            has_here: source.contains(r"\G"),
            source,
        }
    }

    pub fn regex(&self, is_start: bool, is_here: bool) -> Option<&Regex> {
        const NEVER: &str = "\u{ffff}";
        let is_start = is_start || !self.has_start;
        let is_here = is_here || !self.has_here;
        let nth = usize::from(is_start) + 2 * usize::from(is_here);
        let made = self.made[nth].get_or_init(|| {
            let mut source = self.source.clone();
            if !is_start {
                source = source.replace(r"\A", NEVER);
            }
            if !is_here {
                source = source.replace(r"\G", NEVER);
            }
            RegexBuilder::new(&source)
                .oniguruma_mode(true)
                .multi_line(true)
                .backtrack_limit(TRIES)
                .build()
                .ok()
        });
        made.as_ref()
    }
}

/// What a group of a match is.
pub(super) struct Capture {
    pub name: Option<&'static str>,
    pub content: Option<&'static str>,
    /// The rules that are looked for in it.
    pub inside: Option<RuleId>,
}

pub(super) type Captures = Vec<Option<Capture>>;

/// The end of what a rule began, or what each of its lines begins with.
pub(super) struct End {
    pub source: &'static str,
    pub pattern: Arc<Pattern>,
    /// It has words of the beginning in it.
    pub refers: bool,
    pub captures: Captures,
}

pub(super) enum Kind {
    /// Not ready yet: it is in itself.
    Open,
    Match {
        pattern: Arc<Pattern>,
        captures: Captures,
    },
    /// Only others.
    Group,
    Block {
        begin: Arc<Pattern>,
        captures: Captures,
        end: End,
        /// The end is looked for after what can be inside.
        ends_last: bool,
    },
    While {
        begin: Arc<Pattern>,
        captures: Captures,
        goes_on: End,
    },
}

pub(super) struct Rule {
    pub name: Option<&'static str>,
    pub content: Option<&'static str>,
    pub kind: Kind,
    patterns: Vec<RuleId>,
    /// One that it names isn't there.
    is_short: bool,
}

/// One that is put into others where its selector matches.
pub(super) struct Injection {
    pub matcher: Matcher,
    pub priority: i8,
    pub rule: RuleId,
}

/// Where a rule's names are looked up: around it, the innermost first.
#[derive(Clone)]
struct Around {
    names: Vec<&'static Map<String, Value>>,
    grammar: &'static Value,
}

/// A grammar with those that it has in it.
pub(super) struct Grammar {
    library: &'static Library,
    own: &'static Value,
    rules: Vec<Rule>,
    /// By where it is described.
    known: HashMap<usize, RuleId>,
    /// What each rule looks for, once it was asked.
    lists: HashMap<RuleId, Arc<[RuleId]>>,
    pub injections: Vec<Injection>,
    ends: HashMap<String, Arc<Pattern>>,
}

/// Where a rule is described, which no other one is.
fn place(described: &'static Value) -> usize {
    std::ptr::from_ref(described).addr()
}

fn text(value: &'static Value, name: &str) -> Option<&'static str> {
    value[name].as_str()
}

fn refers(source: &str) -> bool {
    let mut letters = source.chars();
    while let Some(letter) = letters.next() {
        if letter == '\\' && letters.next().is_some_and(|next| next.is_ascii_digit()) {
            return true;
        }
    }
    false
}

impl Grammar {
    pub fn new(library: &'static Library, own: &'static Value) -> Self {
        let mut grammar = Self {
            library,
            own,
            rules: Vec::new(),
            known: HashMap::new(),
            lists: HashMap::new(),
            injections: Vec::new(),
            ends: HashMap::new(),
        };
        // The first rule is all of it.
        grammar.whole(own);
        grammar.inject();
        grammar
    }

    pub fn rule(&self, id: RuleId) -> &Rule {
        &self.rules[id]
    }

    fn inject(&mut self) {
        let own = self.own;
        let scope = text(own, "scopeName").unwrap_or_default();
        for (selector, rule) in own["injections"].as_object().into_iter().flatten() {
            let rule = self.compile(rule, &Self::around(own));
            self.inject_at(selector, rule);
        }
        for other in &self.library.grammars {
            let to = other["injectTo"].as_array().into_iter().flatten();
            let is_for = to.filter_map(Value::as_str).any(|to| to == scope);
            if let Some(selector) = text(other, "injectionSelector").filter(|_| is_for) {
                let rule = self.whole(other);
                self.inject_at(selector, rule);
            }
        }
        self.injections.sort_by_key(|injection| injection.priority);
    }

    fn inject_at(&mut self, selector: &str, rule: RuleId) {
        for selector in selectors(selector) {
            self.injections.push(Injection {
                matcher: selector.matcher,
                priority: selector.priority,
                rule,
            });
        }
    }

    fn around(grammar: &'static Value) -> Around {
        Around {
            names: grammar["repository"].as_object().into_iter().collect(),
            grammar,
        }
    }

    /// All of a grammar as one rule.
    fn whole(&mut self, grammar: &'static Value) -> RuleId {
        if let Some(known) = self.known.get(&place(grammar)) {
            return *known;
        }
        let id = self.open(grammar);
        let patterns = &grammar["patterns"];
        let (patterns, is_short) = self.patterns(patterns, &Self::around(grammar));
        self.rules[id] = Rule {
            name: text(grammar, "scopeName"),
            content: None,
            kind: Kind::Group,
            patterns,
            is_short,
        };
        id
    }

    fn open(&mut self, described: &'static Value) -> RuleId {
        let id = self.rules.len();
        self.known.insert(place(described), id);
        self.rules.push(Rule {
            name: None,
            content: None,
            kind: Kind::Open,
            patterns: Vec::new(),
            is_short: false,
        });
        id
    }

    fn compile(&mut self, described: &'static Value, around: &Around) -> RuleId {
        if let Some(known) = self.known.get(&place(described)) {
            return *known;
        }
        let id = self.open(described);
        let own = |name: &str| {
            if described[name].is_null() {
                "captures"
            } else {
                name
            }
            .to_owned()
        };
        let (kind, (patterns, is_short)) = if let Some(source) = text(described, "match") {
            let kind = Kind::Match {
                pattern: Arc::new(Pattern::new(source)),
                captures: self.captures(&described["captures"], around),
            };
            (kind, (Vec::new(), false))
        } else if let Some(begin) = text(described, "begin") {
            let begin = Arc::new(Pattern::new(begin));
            let captures = self.captures(&described[&*own("beginCaptures")], around);
            let kind = if let Some(source) = text(described, "while") {
                let last = &described[&*own("whileCaptures")];
                Kind::While {
                    begin,
                    captures,
                    goes_on: self.end(source, last, around),
                }
            } else {
                let source = text(described, "end").unwrap_or("\u{ffff}");
                let last = &described[&*own("endCaptures")];
                let ends_last = &described["applyEndPatternLast"];
                Kind::Block {
                    begin,
                    captures,
                    end: self.end(source, last, around),
                    ends_last: *ends_last == true || ends_last.as_i64().unwrap_or(0) != 0,
                }
            };
            (kind, self.patterns(&described["patterns"], around))
        } else {
            let mut around = around.clone();
            if let Some(names) = described["repository"].as_object() {
                around.names.insert(0, names);
            }
            let inside = if described["patterns"].is_array() {
                self.patterns(&described["patterns"], &around)
            } else if described["include"].is_string() {
                let found = self.included(described, &around);
                (found.into_iter().collect(), found.is_none())
            } else {
                (Vec::new(), false)
            };
            (Kind::Group, inside)
        };
        self.rules[id] = Rule {
            name: text(described, "name"),
            content: text(described, "contentName"),
            kind,
            patterns,
            is_short,
        };
        id
    }

    fn end(&mut self, source: &'static str, captures: &'static Value, around: &Around) -> End {
        End {
            source,
            pattern: Arc::new(Pattern::new(source)),
            refers: refers(source),
            captures: self.captures(captures, around),
        }
    }

    fn captures(&mut self, described: &'static Value, around: &Around) -> Captures {
        let mut captures = Captures::new();
        let Some(all) = described.as_object() else {
            return captures;
        };
        for (nth, one) in all {
            let Ok(nth) = nth.parse::<usize>() else {
                continue;
            };
            let has_inside = one["patterns"].is_array();
            let capture = Capture {
                name: text(one, "name"),
                content: text(one, "contentName"),
                inside: has_inside.then(|| self.compile(one, around)),
            };
            if captures.len() <= nth {
                captures.resize_with(nth + 1, || None);
            }
            captures[nth] = Some(capture);
        }
        captures
    }

    /// The rules of a list, and whether one of them isn't there.
    fn patterns(&mut self, described: &'static Value, around: &Around) -> (Vec<RuleId>, bool) {
        let all = described.as_array().map_or(&[][..], Vec::as_slice);
        let mut rules = Vec::with_capacity(all.len());
        for one in all {
            let id = if one["include"].is_string() {
                self.included(one, around)
            } else {
                Some(self.compile(one, around))
            };
            let Some(id) = id else {
                continue;
            };
            let rule = &self.rules[id];
            let is_nothing = rule.is_short && rule.patterns.is_empty();
            if !is_nothing {
                rules.push(id);
            }
        }
        let is_short = rules.len() != all.len();
        (rules, is_short)
    }

    fn included(&mut self, described: &'static Value, around: &Around) -> Option<RuleId> {
        let what = text(described, "include")?;
        match what {
            "$self" => return Some(self.whole(around.grammar)),
            "$base" => return Some(self.whole(self.own)),
            _ => {}
        }
        if let Some(name) = what.strip_prefix('#') {
            let found = around.names.iter().find_map(|names| names.get(name))?;
            return Some(self.compile(found, around));
        }
        let (scope, name) = match what.split_once('#') {
            Some((scope, name)) => (scope, Some(name)),
            None => (what, None),
        };
        let other = self.library.of_scope(scope)?;
        match name {
            Some(name) => {
                let found = other["repository"].as_object()?.get(name)?;
                Some(self.compile(found, &Self::around(other)))
            }
            None => Some(self.whole(other)),
        }
    }

    /// What is looked for inside of a rule, but for its end.
    pub fn inside(&mut self, id: RuleId) -> Arc<[RuleId]> {
        if let Some(known) = self.lists.get(&id) {
            return known.clone();
        }
        let mut list = Vec::new();
        if matches!(self.rules[id].kind, Kind::Match { .. }) {
            list.push(id);
        }
        for inside in &self.rules[id].patterns {
            self.collect(*inside, &mut list, 0);
        }
        let list: Arc<[RuleId]> = list.into();
        self.lists.insert(id, list.clone());
        list
    }

    fn collect(&self, id: RuleId, list: &mut Vec<RuleId>, deep: usize) {
        // Groups that are in each other have nothing to look for.
        const DEEPEST: usize = 100;
        let rule = &self.rules[id];
        if !matches!(rule.kind, Kind::Group | Kind::Open) {
            list.push(id);
        } else if deep < DEEPEST {
            for inside in &rule.patterns {
                self.collect(*inside, list, deep + 1);
            }
        }
    }

    /// The end of a rule with these words of its beginning in it.
    pub fn end_with(&mut self, source: &str, line: &str, groups: &Groups) -> Arc<Pattern> {
        let source = with_groups(source, line, groups);
        // Texts have only so many of them, but they are kept for all texts.
        if self.ends.len() > 500 {
            self.ends.clear();
        }
        let ends = self.ends.entry(source);
        let source = ends.key().clone();
        ends.or_insert_with(|| Arc::new(Pattern::new(&source)))
            .clone()
    }
}

fn group<'a>(line: &'a str, groups: &Groups, nth: usize) -> &'a str {
    let found = groups.get(nth).copied().flatten();
    found.map_or("", |(start, end)| &line[start..end])
}

/// `source` with what each `\1` in it stands for.
fn with_groups(source: &str, line: &str, groups: &Groups) -> String {
    static GROUP: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\\(\d+)").expect("a constant pattern is valid"));
    let put = GROUP.replace_all(source, |found: &regex::Captures<'_>| {
        let nth = found[1].parse().unwrap_or(usize::MAX);
        let mut put = String::new();
        for letter in group(line, groups, nth).chars() {
            if r"-\{}*+?|^$.,[]()#".contains(letter) || letter.is_whitespace() {
                put.push('\\');
            }
            put.push(letter);
        }
        put
    });
    put.into_owned()
}

/// The name of a scope with what each `$1` in it stands for.
pub(super) fn named(name: &str, line: &str, groups: &Groups) -> String {
    static GROUP: LazyLock<regex::Regex> = LazyLock::new(|| {
        let group = r"\$(\d+)|\$\{(\d+):/(downcase|upcase)\}";
        regex::Regex::new(group).expect("a constant pattern is valid")
    });
    if !name.contains('$') {
        return name.to_owned();
    }
    let put = GROUP.replace_all(name, |found: &regex::Captures<'_>| {
        let nth = found.get(1).or(found.get(2));
        let nth = nth.and_then(|nth| nth.as_str().parse().ok());
        let text = group(line, groups, nth.unwrap_or(usize::MAX));
        let text = text.trim_start_matches('.');
        match found.get(3).map(|how| how.as_str()) {
            Some("downcase") => text.to_lowercase(),
            Some(_) => text.to_uppercase(),
            None => text.to_owned(),
        }
    });
    put.into_owned()
}
