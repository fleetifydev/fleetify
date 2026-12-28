//! Goes through the lines of a text with a grammar's rules, as VS Code does
//! (`vscode-textmate`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use super::grammar::{named, Captures, Grammar, Groups, Kind, Pattern, RuleId};
use super::theme::{Painter, Scopes, Style};

type Inside = Option<Rc<Scopes>>;

/// How many rules can be in each other. A text in which more are is given up:
/// going through them, and letting go of them, takes the stack.
const DEEPEST: usize = 300;

/// The rules that a place in the text is in, the innermost first.
struct State {
    parent: Option<Rc<State>>,
    rule: RuleId,
    /// How many it is in.
    depth: usize,
    /// Where it began on this line.
    entered: Option<usize>,
    /// What was found last before that.
    anchor: Option<usize>,
    /// Its beginning reached the end of its line.
    began_at_end: bool,
    /// Its end, where that has words of its beginning in it.
    end: Option<Arc<Pattern>>,
    /// The scopes of all of it, and of what is between its beginning and end.
    name: Inside,
    content: Inside,
}

/// What was found, and by which rule: `None` for the end of the one that it is
/// in.
struct Found {
    rule: Option<RuleId>,
    groups: Groups,
}

impl Found {
    fn whole(&self) -> (usize, usize) {
        self.groups[0].unwrap_or_default()
    }
}

/// Where a pattern matches next on this line, by the pattern.
type Next = HashMap<*const Pattern, (usize, Option<usize>)>;

/// The stretches of a line that look alike.
#[derive(Default)]
struct Line {
    stretches: Vec<(usize, Style)>,
    end: usize,
}

pub(super) struct Lines<'a> {
    grammar: &'a mut Grammar,
    painter: &'a mut Painter,
    state: Rc<State>,
    is_first: bool,
    next: Next,
    line: Line,
    /// When it is given up.
    until: Instant,
}

impl<'a> Lines<'a> {
    pub fn new(grammar: &'a mut Grammar, painter: &'a mut Painter, until: Instant) -> Self {
        let name = painter.enter(None, grammar.rule(0).name);
        let state = State {
            parent: None,
            rule: 0,
            depth: 0,
            entered: None,
            anchor: None,
            began_at_end: false,
            end: None,
            content: name.clone(),
            name,
        };
        Self {
            grammar,
            painter,
            state: Rc::new(state),
            is_first: true,
            next: Next::new(),
            line: Line::default(),
            until,
        }
    }

    /// Where each stretch of the next line ends, and how it looks. `line` has
    /// its end in it. Nothing once it took too long
    /// or went too deep.
    pub fn go_on(&mut self, line: &str) -> Option<Vec<(usize, Style)>> {
        self.next.clear();
        self.line = Line::default();
        let state = fresh(&self.state);
        self.state = self.tokenize(line, self.is_first, 0, state, true)?;
        self.is_first = false;
        Some(std::mem::take(&mut self.line.stretches))
    }

    fn produce(&mut self, scopes: &Inside, end: usize) {
        if self.line.end >= end {
            return;
        }
        let style = scopes.as_ref();
        let style = style.map_or(self.painter.usual(), |scopes| scopes.style);
        self.line.end = end;
        match self.line.stretches.last_mut() {
            Some((last, same)) if *same == style => *last = end,
            _ => self.line.stretches.push((end, style)),
        }
    }

    fn tokenize(
        &mut self,
        line: &str,
        mut is_first: bool,
        mut at: usize,
        mut state: Rc<State>,
        goes_on: bool,
    ) -> Option<Rc<State>> {
        let mut anchor = None;
        if goes_on {
            (state, at, anchor, is_first) = self.go_on_with(line, is_first, at, state)?;
        }
        loop {
            if state.depth > DEEPEST || Instant::now() > self.until {
                return None;
            }
            let Some(found) = self.find(line, is_first, at, &state, anchor) else {
                self.produce(&state.content, line.len());
                return Some(state);
            };
            let (start, end) = found.whole();
            let has_moved = end > at;
            self.produce(&state.content, start);
            if let Some(rule) = found.rule {
                let before = state.clone();
                let grammar = &*self.grammar;
                let name = grammar.rule(rule).name;
                let name = name.map(|name| named(name, line, &found.groups));
                let scopes = self.painter.enter(state.content.as_ref(), name.as_deref());
                let found_last = anchor;
                let entered = |end, content| {
                    Rc::new(State {
                        parent: Some(before.clone()),
                        rule,
                        depth: before.depth + 1,
                        entered: Some(at),
                        anchor: found_last,
                        began_at_end: found.whole().1 == line.len(),
                        end,
                        name: scopes.clone(),
                        content,
                    })
                };
                let begun = entered(None, scopes.clone());
                self.capture(line, is_first, &begun, At::Begin(rule), &found.groups)?;
                self.produce(&begun.content, end);
                let is_match = matches!(self.grammar.rule(rule).kind, Kind::Match { .. });
                if is_match {
                    if !has_moved {
                        // It would find the same for ever.
                        let state = before.parent.clone().unwrap_or(before);
                        self.produce(&state.content, line.len());
                        return Some(state);
                    }
                } else {
                    anchor = Some(end);
                    let content = self.grammar.rule(rule).content;
                    let content = content.map(|name| named(name, line, &found.groups));
                    let content = self.painter.enter(scopes.as_ref(), content.as_deref());
                    let last = match &self.grammar.rule(rule).kind {
                        Kind::Block { end, .. } => Some(end),
                        Kind::While { goes_on, .. } => Some(goes_on),
                        _ => None,
                    };
                    let source = last.filter(|end| end.refers).map(|end| end.source);
                    let last =
                        source.map(|source| self.grammar.end_with(source, line, &found.groups));
                    let next = entered(last, content);
                    if !has_moved && is_in_itself(&next, at) {
                        self.produce(&before.content, line.len());
                        return Some(before);
                    }
                    state = next;
                }
            } else {
                let ended = Rc::new(State {
                    content: state.name.clone(),
                    ..shallow(&state)
                });
                self.capture(line, is_first, &ended, At::End(state.rule), &found.groups)?;
                self.produce(&ended.content, end);
                anchor = ended.anchor;
                let Some(parent) = state.parent.clone() else {
                    return Some(state);
                };
                if !has_moved && state.entered == Some(at) {
                    self.produce(&ended.content, line.len());
                    return Some(ended);
                }
                state = parent;
            }
            if has_moved {
                at = end;
                is_first = false;
            }
        }
    }

    /// Whether the rules that go on for as long as each line begins with
    /// something do so.
    fn go_on_with(
        &mut self,
        line: &str,
        mut is_first: bool,
        mut at: usize,
        mut state: Rc<State>,
    ) -> Option<(Rc<State>, usize, Option<usize>, bool)> {
        let mut anchor = state.began_at_end.then_some(0);
        let mut all = Vec::new();
        let mut around = Some(state.clone());
        while let Some(one) = around {
            around = one.parent.clone();
            if matches!(self.grammar.rule(one.rule).kind, Kind::While { .. }) {
                all.push(one);
            }
        }
        while let Some(one) = all.pop() {
            let Kind::While { goes_on, .. } = &self.grammar.rule(one.rule).kind else {
                continue;
            };
            let pattern = one.end.as_ref().unwrap_or(&goes_on.pattern).clone();
            let start = start_of(&pattern, line, is_first, at, anchor, &mut self.next);
            let groups =
                start.and_then(|_| groups_of(&pattern, line, is_first, at, anchor == Some(at)));
            let Some(groups) = groups else {
                state = one.parent.clone().unwrap_or(one);
                break;
            };
            let (start, end) = groups[0].unwrap_or_default();
            self.produce(&one.content, start);
            self.capture(line, is_first, &one, At::End(one.rule), &groups)?;
            self.produce(&one.content, end);
            anchor = Some(end);
            if end > at {
                at = end;
                is_first = false;
            }
        }
        Some((state, at, anchor, is_first))
    }

    /// What comes next on the line.
    fn find(
        &mut self,
        line: &str,
        is_first: bool,
        at: usize,
        state: &Rc<State>,
        anchor: Option<usize>,
    ) -> Option<Found> {
        let own = self.find_in(
            line,
            is_first,
            at,
            state.rule,
            state.end.as_ref(),
            anchor,
            true,
        );
        if self.grammar.injections.is_empty() {
            return own.and_then(|own| self.found(own, line, is_first, at, anchor));
        }
        let mut names = Vec::new();
        let mut around = state.content.as_ref();
        while let Some(scopes) = around {
            names.push(&*scopes.name);
            around = scopes.parent.as_ref();
        }
        names.reverse();
        let mut best: Option<(Ahead, i8)> = None;
        for nth in 0..self.grammar.injections.len() {
            let injection = &self.grammar.injections[nth];
            if !injection.matcher.matches(&names) {
                continue;
            }
            let (rule, priority) = (injection.rule, injection.priority);
            let one = self.find_in(line, is_first, at, rule, None, anchor, false);
            let Some(one) = one else {
                continue;
            };
            if best.as_ref().is_none_or(|(best, _)| one.start < best.start) {
                let is_here = one.start == at;
                best = Some((one, priority));
                if is_here {
                    break;
                }
            }
        }
        let next = match (own, best) {
            (Some(own), Some((other, priority))) => {
                let is_first = other.start < own.start;
                if is_first || priority == -1 && other.start == own.start {
                    other
                } else {
                    own
                }
            }
            (own, other) => own.or(other.map(|(other, _)| other))?,
        };
        self.found(next, line, is_first, at, anchor)
    }

    fn found(
        &self,
        next: Ahead,
        line: &str,
        is_first: bool,
        at: usize,
        anchor: Option<usize>,
    ) -> Option<Found> {
        let groups = groups_of(&next.pattern, line, is_first, at, anchor == Some(at))?;
        Some(Found {
            rule: next.rule,
            groups,
        })
    }

    #[expect(clippy::too_many_arguments, reason = "where it looks, and for what")]
    fn find_in(
        &mut self,
        line: &str,
        is_first: bool,
        at: usize,
        rule: RuleId,
        end: Option<&Arc<Pattern>>,
        anchor: Option<usize>,
        has_end: bool,
    ) -> Option<Ahead> {
        let list = self.grammar.inside(rule);
        let last = match &self.grammar.rule(rule).kind {
            Kind::Block {
                end: own,
                ends_last,
                ..
            } if has_end => Some((end.unwrap_or(&own.pattern).clone(), *ends_last)),
            _ => None,
        };
        let mut best: Option<Ahead> = None;
        let mut look = |rule: Option<RuleId>, pattern: &Arc<Pattern>, next: &mut Next| {
            if best.as_ref().is_some_and(|best| best.start == at) {
                return;
            }
            let start = start_of(pattern, line, is_first, at, anchor, next);
            if let Some(start) = start {
                if best.as_ref().is_none_or(|best| start < best.start) {
                    best = Some(Ahead {
                        rule,
                        pattern: pattern.clone(),
                        start,
                    });
                }
            }
        };
        if let Some((end, false)) = &last {
            look(None, end, &mut self.next);
        }
        for one in &*list {
            let pattern = match &self.grammar.rule(*one).kind {
                Kind::Match { pattern, .. } => pattern,
                Kind::Block { begin, .. } | Kind::While { begin, .. } => begin,
                Kind::Group | Kind::Open => continue,
            };
            look(Some(*one), pattern, &mut self.next);
        }
        if let Some((end, true)) = &last {
            look(None, end, &mut self.next);
        }
        best
    }

    /// Gives the groups of a match their scopes.
    fn capture(
        &mut self,
        line: &str,
        is_first: bool,
        state: &Rc<State>,
        at: At,
        groups: &Groups,
    ) -> Option<()> {
        let count = self.captures(at).len().min(groups.len());
        let most = groups[0].unwrap_or_default().1;
        // Those that the place is in: a group can be in another.
        let mut around: Vec<(Inside, usize)> = Vec::new();
        for (nth, found) in groups.iter().enumerate().take(count) {
            let Some(capture) = &self.captures(at)[nth] else {
                continue;
            };
            let Some((start, end)) = found.filter(|(start, end)| start != end) else {
                continue;
            };
            if start > most {
                break;
            }
            let (name, content, inside) = (capture.name, capture.content, capture.inside);
            while let Some((scopes, last)) = around.pop_if(|(_, last)| *last <= start) {
                self.produce(&scopes, last);
            }
            let here = around.last();
            let here = here.map_or(&state.content, |(scopes, _)| scopes).clone();
            self.produce(&here, start);
            let name = name.map(|name| named(name, line, groups));
            if let Some(rule) = inside {
                let content = content.map(|name| named(name, line, groups));
                let name = self.painter.enter(state.content.as_ref(), name.as_deref());
                let content = self.painter.enter(name.as_ref(), content.as_deref());
                let inner = Rc::new(State {
                    parent: Some(state.clone()),
                    rule,
                    depth: state.depth + 1,
                    entered: Some(start),
                    anchor: None,
                    began_at_end: false,
                    end: None,
                    name,
                    content,
                });
                // What was found on the whole line may end after this.
                let kept = std::mem::take(&mut self.next);
                let is_first = is_first && start == 0;
                self.tokenize(&line[..end], is_first, start, inner, false)?;
                self.next = kept;
            } else if let Some(name) = name {
                let scopes = self.painter.enter(here.as_ref(), Some(&name));
                around.push((scopes, end));
            }
        }
        while let Some((scopes, last)) = around.pop() {
            self.produce(&scopes, last);
        }
        Some(())
    }

    fn captures(&self, at: At) -> &Captures {
        let (At::Begin(rule) | At::End(rule)) = at;
        match (&self.grammar.rule(rule).kind, at) {
            (Kind::Match { captures, .. }, _)
            | (Kind::Block { captures, .. } | Kind::While { captures, .. }, At::Begin(_)) => {
                captures
            }
            (Kind::Block { end, .. } | Kind::While { goes_on: end, .. }, At::End(_)) => {
                &end.captures
            }
            (Kind::Group | Kind::Open, _) => {
                const NONE: &Captures = &Captures::new();
                NONE
            }
        }
    }
}

/// Which match of a rule its groups are of.
#[derive(Clone, Copy)]
enum At {
    Begin(RuleId),
    End(RuleId),
}

/// The next match of one of the rules.
struct Ahead {
    rule: Option<RuleId>,
    pattern: Arc<Pattern>,
    start: usize,
}

fn start_of(
    pattern: &Arc<Pattern>,
    line: &str,
    is_first: bool,
    at: usize,
    anchor: Option<usize>,
    next: &mut Next,
) -> Option<usize> {
    let key = Arc::as_ptr(pattern);
    if !pattern.has_here {
        if let Some((from, start)) = next.get(&key) {
            // It is still ahead, or there was none any more.
            if *from <= at && start.is_none_or(|start| start >= at) {
                return *start;
            }
        }
    }
    let regex = pattern.regex(is_first, anchor == Some(at))?;
    let start = regex.find_from_pos(line, at).ok().flatten();
    let start = start.map(|found| found.start());
    if !pattern.has_here {
        next.insert(key, (at, start));
    }
    start
}

fn groups_of(
    pattern: &Pattern,
    line: &str,
    is_first: bool,
    at: usize,
    is_here: bool,
) -> Option<Groups> {
    let regex = pattern.regex(is_first, is_here)?;
    let found = regex.captures_from_pos(line, at).ok().flatten()?;
    let groups = found.iter();
    let groups = groups.map(|group| group.map(|group| (group.start(), group.end())));
    Some(groups.collect())
}

/// Whether the rule that just began is in itself at the same place, where it
/// would begin for ever.
fn is_in_itself(state: &State, at: usize) -> bool {
    let mut around = state.parent.as_ref();
    while let Some(one) = around.filter(|one| one.entered == Some(at)) {
        if one.rule == state.rule {
            return true;
        }
        around = one.parent.as_ref();
    }
    false
}

fn shallow(state: &State) -> State {
    State {
        parent: state.parent.clone(),
        rule: state.rule,
        depth: state.depth,
        entered: state.entered,
        anchor: state.anchor,
        began_at_end: state.began_at_end,
        end: state.end.clone(),
        name: state.name.clone(),
        content: state.content.clone(),
    }
}

/// The same on a new line, where nothing has begun yet.
fn fresh(state: &Rc<State>) -> Rc<State> {
    if state.entered.is_none() && state.anchor.is_none() {
        return state.clone();
    }
    Rc::new(State {
        parent: state.parent.as_ref().map(fresh),
        entered: None,
        anchor: None,
        ..shallow(state)
    })
}
