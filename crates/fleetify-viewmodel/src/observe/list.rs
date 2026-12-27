//! What changed in a list.

use std::collections::HashSet;
use std::hash::Hash;
use std::ops::Range;
use std::sync::Arc;

/// One change of a list, its places as they are when it is applied.
#[derive(Debug, Clone, PartialEq)]
pub enum ListChange<T> {
    /// `items` take the place of the `removed` items from `at` on.
    Spliced {
        at: usize,
        removed: usize,
        items: Vec<T>,
    },
    /// The item at `from` goes to `to`, its place once it was taken out.
    Moved { from: usize, to: usize },
    /// The item at `at` is the same one, with something new to it.
    Updated { at: usize, item: T },
}

impl<T> ListChange<T> {
    /// Carries the change out on `list`.
    pub fn apply(self, list: &mut Vec<T>) {
        match self {
            Self::Spliced { at, removed, items } => {
                list.splice(at..at + removed, items);
            }
            Self::Moved { from, to } => {
                let item = list.remove(from);
                list.insert(to, item);
            }
            Self::Updated { at, item } => list[at] = item,
        }
    }
}

/// What turns `old` into `new`. `key` names an item: two with the same key
/// are the same item at two times.
pub(crate) fn changes<T, K>(
    old: &[Arc<T>],
    new: &[Arc<T>],
    key: impl Fn(&T) -> K,
) -> Vec<ListChange<Arc<T>>>
where
    T: PartialEq,
    K: Eq + Hash,
{
    let same = |a: &Arc<T>, b: &Arc<T>| Arc::ptr_eq(a, b) || a == b;
    let named = |a: &Arc<T>, b: &Arc<T>| Arc::ptr_eq(a, b) || key(a) == key(b);

    // Most of a list stays: only what is between the first and the last item
    // that moved, came or went is looked at closely.
    let start = old.iter().zip(new).take_while(|(a, b)| named(a, b)).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| named(a, b))
        .count();
    let (old_end, new_end) = (old.len() - end, new.len() - end);

    let mut changes = Vec::new();
    let update = |at: usize, a: &Arc<T>, b: &Arc<T>| {
        (!same(a, b)).then(|| ListChange::Updated {
            at,
            item: b.clone(),
        })
    };
    let middle = &new[start..new_end];
    if old_end > start || !middle.is_empty() {
        rearrange(&old[start..old_end], middle, &key, start, &mut changes);
    }
    let head = (0..start).zip(old.iter().zip(new));
    let tail = (new_end..new.len()).zip(old[old_end..].iter().zip(&new[new_end..]));
    changes.extend(head.chain(tail).filter_map(|(at, (a, b))| update(at, a, b)));
    changes
}

/// Turns `old`, which starts at `offset`, into `new`: takes out what is gone,
/// then goes through `new` and puts each item in its place.
fn rearrange<T, K>(
    old: &[Arc<T>],
    new: &[Arc<T>],
    key: &impl Fn(&T) -> K,
    offset: usize,
    changes: &mut Vec<ListChange<Arc<T>>>,
) where
    T: PartialEq,
    K: Eq + Hash,
{
    let kept: HashSet<K> = new.iter().map(|item| key(item)).collect();
    let had: HashSet<K> = old.iter().map(|item| key(item)).collect();
    // Nothing stays, or two items go by one name and can't be told apart.
    let named = kept.len() == new.len() && had.len() == old.len();
    if !named || kept.is_disjoint(&had) {
        changes.push(ListChange::Spliced {
            at: offset,
            removed: old.len(),
            items: new.to_vec(),
        });
        return;
    }

    let mut now: Vec<&Arc<T>> = old.iter().collect();
    let gone = runs(old.len(), |at| !kept.contains(&key(&old[at])));
    for run in gone.into_iter().rev() {
        now.drain(run.clone());
        changes.push(ListChange::Spliced {
            at: offset + run.start,
            removed: run.len(),
            items: vec![],
        });
    }

    let come = runs(new.len(), |at| !had.contains(&key(&new[at])));
    let mut come = come.into_iter().peekable();
    let mut at = 0;
    while at < new.len() {
        if let Some(run) = come.next_if(|run| run.start == at) {
            now.splice(at..at, &new[run.clone()]);
            changes.push(ListChange::Spliced {
                at: offset + at,
                removed: 0,
                items: new[run.clone()].to_vec(),
            });
            at = run.end;
            continue;
        }
        let item = &new[at];
        let name = key(item);
        // It is among those left: all of `new` that is not new is.
        let from = now[at..].iter().position(|have| key(have) == name);
        if let Some(from) = from.filter(|from| *from > 0) {
            let moved = now.remove(at + from);
            now.insert(at, moved);
            changes.push(ListChange::Moved {
                from: offset + at + from,
                to: offset + at,
            });
        }
        if !Arc::ptr_eq(now[at], item) && now[at] != item {
            changes.push(ListChange::Updated {
                at: offset + at,
                item: item.clone(),
            });
        }
        at += 1;
    }
}

/// The runs of places below `len` that `is` holds for.
fn runs(len: usize, is: impl Fn(usize) -> bool) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for at in (0..len).filter(|at| is(*at)) {
        match runs.last_mut() {
            Some(run) if run.end == at => run.end += 1,
            _ => runs.push(at..at + 1),
        }
    }
    runs
}
