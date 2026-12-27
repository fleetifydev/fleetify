//! What dropping a session's row on another one does.
//!
//! A session is dragged only among those of its own project: dragging never
//! moves it to another. Dropped on a pinned one it is pinned, and dropped on
//! one that isn't, no longer.

/// A session as its place in the list counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub id: String,
    /// Its project, by the name its heading shows.
    pub group: String,
    pub pinned: bool,
}

/// What a drop does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drop {
    /// Nothing: it was dropped on itself, or one of the two is gone.
    Nothing,
    /// Nothing: the two are of different projects.
    Refused,
    /// `order` is the whole list's new order.
    Reorder {
        order: Vec<String>,
    },
    Pin {
        order: Vec<String>,
    },
    Unpin {
        order: Vec<String>,
    },
}

/// What dropping `dragged` on `target` does to `list`.
pub fn plan_drop(list: &[Place], dragged: &str, target: &str) -> Drop {
    if dragged == target {
        return Drop::Nothing;
    }
    let find = |id: &str| list.iter().position(|place| place.id == id);
    let (Some(from), Some(onto)) = (find(dragged), find(target)) else {
        return Drop::Nothing;
    };
    let (from_place, onto_place) = (&list[from], &list[onto]);
    if from_place.group != onto_place.group {
        return Drop::Refused;
    }
    let mut order: Vec<String> = list.iter().map(|place| place.id.clone()).collect();
    let moved = order.remove(from);
    // It takes the target's place, which moved up if it was after it.
    order.insert(if onto > from { onto - 1 } else { onto }, moved);
    match (from_place.pinned, onto_place.pinned) {
        (true, false) => Drop::Unpin { order },
        (false, true) => Drop::Pin { order },
        _ => Drop::Reorder { order },
    }
}

/// Whether dropping `dragged` on `target` does anything.
pub fn can_drop(list: &[Place], dragged: &str, target: &str) -> bool {
    !matches!(
        plan_drop(list, dragged, target),
        Drop::Nothing | Drop::Refused
    )
}
