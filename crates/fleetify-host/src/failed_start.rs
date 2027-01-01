//! An app that couldn't start: what its user is told of that, and the line of it in the
//! log.

use fleetify_desktop::logging;

use crate::paths;

/// How many letters of it the user is told.
const MOST: usize = 500;

/// Notes in the log why the app couldn't start, and returns that as its user may see
/// it. The apps say "Fleetify couldn't start: " before it.
pub fn note(why: &str) -> String {
    let why = readable(why);
    // A build without a home of its own has no log, and mustn't write to the installed
    // app's.
    if let Ok(folders) = paths::folders() {
        if let Err(error) = logging::note_failed_start(folders.log, &why) {
            eprintln!("[logging] why Fleetify couldn't start isn't in the log: {error}");
        }
    }
    why
}

/// `why` in one paragraph that isn't too long, without what looks like a key. It may
/// come from a library, and a panic says anything.
fn readable(why: &str) -> String {
    let why = logging::redact(why);
    let words: Vec<&str> = why
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let why = words.join(" ");
    match why.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", &why[..end]),
        None => why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_gets_one_paragraph_without_keys() {
        let key = format!("sk-{}", "a1b2c3d4".repeat(4));
        let why = format!("no device\n\tfor {key}\0 here");
        let readable = readable(&why);
        assert!(readable.starts_with("no device for "), "{readable}");
        assert!(readable.ends_with(" here"), "{readable}");
        assert!(!readable.contains("a1b2c3d4"), "{readable}");
    }

    #[test]
    fn a_long_reason_is_cut() {
        let readable = readable(&"ü".repeat(MOST + 1));
        assert_eq!(readable.chars().count(), MOST + 1);
        assert!(readable.ends_with('…'));
    }
}
