//! Places in a text. Swift counts them in UTF-16 units, the core in bytes.

use std::ops::Range;

use super::state::TextRange;

/// The place `at`, a byte of `text`, in UTF-16 units.
pub(super) fn of(text: &str, at: usize) -> usize {
    text[..at].chars().map(char::len_utf16).sum()
}

/// The byte of `text` that is `units` on. Inside a character it is that one's
/// start, and past the end the end.
pub(super) fn byte(text: &str, units: usize) -> usize {
    let mut passed = 0;
    for (at, letter) in text.char_indices() {
        passed += letter.len_utf16();
        if passed > units {
            return at;
        }
    }
    text.len()
}

pub(super) fn range(text: &str, at: Range<usize>) -> TextRange {
    let start = of(text, at.start);
    TextRange {
        start,
        length: of(&text[at.start..], at.len()),
    }
}
