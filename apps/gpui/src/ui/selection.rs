//! Text selected with the pointer, over all the texts of a page.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{point, px, Bounds, Pixels, Point};

/// Where a text is among the others of its page: what holds it, and its place
/// in there.
pub type TextKey = (usize, u64);

/// A place in a text: the text, and a byte of it.
type At = (TextKey, usize);

/// The texts of a page as they were last drawn, and what is selected of them.
#[derive(Clone, Default)]
pub struct Texts(Rc<RefCell<Inner>>);

#[derive(Default)]
struct Inner {
    places: Vec<Place>,
    /// Every text that was on screen since something is selected: some of it
    /// may be off screen by now.
    seen: BTreeMap<TextKey, String>,
    /// Where the selection was started, and where it is now.
    range: Option<(At, At)>,
    /// What the first click selected, which stays so.
    first: Option<(At, At)>,
    /// What a drag selects by.
    by: By,
    dragged: bool,
    /// Where the button was pressed that is still down.
    pressed: Option<Point<Pixels>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum By {
    #[default]
    Letters,
    Words,
    Texts,
}

/// A text on screen.
pub struct Place {
    pub key: TextKey,
    pub bounds: Bounds<Pixels>,
    pub text: String,
    pub lines: Vec<PlacedLine>,
}

pub struct PlacedLine {
    pub top: Pixels,
    pub bottom: Pixels,
    /// The bytes that letters start at, each with where that is, and where the
    /// line ends.
    pub stops: Vec<(usize, Pixels)>,
}

impl PlacedLine {
    /// The byte nearest to `x`.
    fn nearest(&self, x: Pixels) -> usize {
        let next = self.stops.partition_point(|(_, at)| *at <= x);
        let before = next.checked_sub(1).and_then(|nth| self.stops.get(nth));
        match (before, self.stops.get(next)) {
            (Some(one), Some(other)) if x - one.1 > other.1 - x => other.0,
            (Some(one), _) | (None, Some(one)) => one.0,
            (None, None) => 0,
        }
    }

    fn x_of(&self, byte: usize) -> Pixels {
        let nth = self.stops.partition_point(|(index, _)| *index < byte);
        let stop = self.stops.get(nth).or(self.stops.last());
        stop.map_or(px(0.0), |(_, at)| *at)
    }
}

impl Texts {
    /// Forgets where the texts were: the page is drawn anew.
    pub fn begin(&self) {
        self.0.borrow_mut().places.clear();
    }

    /// Forgets the texts and what is selected of them.
    pub fn clear(&self) {
        *self.0.borrow_mut() = Inner::default();
    }

    pub(super) fn place(&self, place: Place) {
        let mut inner = self.0.borrow_mut();
        if inner.range.is_some() {
            inner.seen.insert(place.key, place.text.clone());
        }
        inner.places.push(place);
    }

    /// Where a text's selected part is on screen, a rectangle for each line.
    pub(super) fn washed(&self, key: TextKey) -> Vec<(Point<Pixels>, Point<Pixels>)> {
        let inner = self.0.borrow();
        let place = inner.places.iter().rev().find(|place| place.key == key);
        let (Some(place), Some((from, to))) = (place, inner.ordered()) else {
            return Vec::new();
        };
        let Some(range) = part(key, place.text.len(), from, to) else {
            return Vec::new();
        };
        let of_line = |line: &PlacedLine| {
            let (first, last) = (line.stops.first()?.0, line.stops.last()?.0);
            let (start, end) = (range.start.max(first), range.end.min(last));
            (start < end).then(|| {
                (
                    point(line.x_of(start), line.top),
                    point(line.x_of(end), line.bottom),
                )
            })
        };
        place.lines.iter().filter_map(of_line).collect()
    }

    pub fn is_any_selected(&self) -> bool {
        let inner = self.0.borrow();
        inner.range.is_some_and(|(from, to)| from != to)
    }

    /// Starts to select at `at`: letters, or with a second click the word
    /// there, or with a third the whole text.
    pub fn press(&self, at: Point<Pixels>, clicks: usize) {
        let mut inner = self.0.borrow_mut();
        inner.seen = inner
            .places
            .iter()
            .map(|place| (place.key, place.text.clone()))
            .collect();
        inner.by = match clicks {
            0 | 1 => By::Letters,
            2 => By::Words,
            _ => By::Texts,
        };
        let on_text = inner.places.iter().any(|place| place.bounds.contains(&at));
        inner.first = inner.at(at).map(|here| match inner.by {
            By::Words | By::Texts if on_text => inner.around(here),
            _ => (here, here),
        });
        inner.range = inner.first;
        inner.dragged = true;
        inner.pressed = Some(at);
    }

    /// Selects up to `at`. Returns whether that changed anything.
    pub fn drag(&self, at: Point<Pixels>) -> bool {
        let mut inner = self.0.borrow_mut();
        let (true, Some(first), Some(here)) = (inner.dragged, inner.first, inner.at(at)) else {
            return false;
        };
        let (start, end) = inner.around(here);
        let next = if here < first.0 {
            (first.1, start)
        } else {
            (first.0, end.max(first.1))
        };
        let changed = inner.range != Some(next);
        inner.range = Some(next);
        changed
    }

    pub fn release(&self) {
        let mut inner = self.0.borrow_mut();
        inner.dragged = false;
        inner.pressed = None;
    }

    /// Where the button was pressed that is still down.
    pub(super) fn pressed(&self) -> Option<Point<Pixels>> {
        self.0.borrow().pressed
    }

    /// The selected text.
    pub fn selected(&self) -> Option<String> {
        let inner = self.0.borrow();
        let (from, to) = inner.ordered().filter(|(from, to)| from != to)?;
        let parts: Vec<_> = inner
            .seen
            .range(from.0..=to.0)
            .filter_map(|(key, text)| text.get(part(*key, text.len(), from, to)?))
            .collect();
        Some(parts.join("\n"))
    }
}

impl Texts {
    /// The same of a page whose texts are all in `lines`, in their order: also
    /// those that never were on screen, and empty ones.
    pub fn selected_of<'a>(
        &self,
        lines: impl Iterator<Item = (TextKey, &'a str)>,
    ) -> Option<String> {
        let inner = self.0.borrow();
        let (from, to) = inner.ordered().filter(|(from, to)| from != to)?;
        let lines = lines.filter(|(key, _)| (from.0..=to.0).contains(key));
        let lines = lines.map(|(key, text)| {
            let range = part(key, text.len(), from, to);
            range.and_then(|range| text.get(range)).unwrap_or_default()
        });
        Some(lines.collect::<Vec<_>>().join("\n"))
    }
}

/// What of the text `key`, which is `len` long, is between two places.
fn part(key: TextKey, len: usize, from: At, to: At) -> Option<Range<usize>> {
    if key < from.0 || key > to.0 {
        return None;
    }
    let start = if key == from.0 { from.1 } else { 0 };
    let end = if key == to.0 { to.1 } else { len };
    (start < end).then_some(start..end)
}

impl Inner {
    fn ordered(&self) -> Option<(At, At)> {
        self.range.map(|(from, to)| (from.min(to), from.max(to)))
    }

    /// The place in a text that is nearest to `at`: of the texts beside each
    /// other there, the nearest one, else the one above.
    fn at(&self, at: Point<Pixels>) -> Option<At> {
        let away = |start: Pixels, end: Pixels, at: Pixels| (start - at).max(at - end).max(px(0.0));
        let nearest = self.places.iter().min_by(|one, other| {
            let distance = |place: &Place| {
                let bounds = place.bounds;
                (
                    f32::from(away(bounds.top(), bounds.bottom(), at.y)),
                    f32::from(away(bounds.left(), bounds.right(), at.x)),
                )
            };
            let (one, other) = (distance(one), distance(other));
            one.0.total_cmp(&other.0).then(one.1.total_cmp(&other.1))
        })?;
        let first = nearest.lines.first()?;
        if at.y < first.top {
            return Some((nearest.key, 0));
        }
        let line = nearest.lines.iter().find(|line| at.y < line.bottom);
        let byte = line.map_or(nearest.text.len(), |line| line.nearest(at.x));
        Some((nearest.key, byte))
    }

    /// What is selected at once at a place: nothing, its word or its text.
    fn around(&self, (key, byte): At) -> (At, At) {
        let text = self.seen.get(&key).map_or("", String::as_str);
        let range = match self.by {
            By::Letters => byte..byte,
            By::Texts => 0..text.len(),
            By::Words => word_at(text, byte),
        };
        ((key, range.start), (key, range.end))
    }
}

/// The word at `byte` of `text`, or the one sign there.
fn word_at(text: &str, byte: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    let (Some(before), Some(after)) = (text.get(..byte), text.get(byte..)) else {
        return byte..byte;
    };
    let start = before.trim_end_matches(is_word).len();
    let end = byte + (after.len() - after.trim_start_matches(is_word).len());
    if start < end {
        return start..end;
    }
    let sign = after.chars().next().map_or(0, char::len_utf8);
    byte..byte + sign
}
