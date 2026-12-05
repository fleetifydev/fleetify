//! Double square brackets in text that came from somewhere else.

/// `s` with its double brackets turned into lookalikes (`[[` → `⟦`,
/// `]]` → `⟧`). For text an agent or a user controls, such as a session
/// title, before it goes into a prompt that treats double brackets as markup.
pub fn neutralize(s: &str) -> String {
    s.replace("[[", "⟦").replace("]]", "⟧")
}

/// Whether `s` holds double brackets. A session title may not.
pub fn has_double_brackets(s: &str) -> bool {
    s.contains("[[") || s.contains("]]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutralize_turns_double_brackets_into_lookalikes() {
        assert_eq!(neutralize("a [[b]] c"), "a ⟦b⟧ c");
        assert_eq!(neutralize("[[[x]]]"), "⟦[x⟧]");
        assert_eq!(neutralize("fix the [bug]"), "fix the [bug]");
    }

    #[test]
    fn has_double_brackets_sees_either_side() {
        assert!(has_double_brackets("a [[b"));
        assert!(has_double_brackets("b]] a"));
        assert!(!has_double_brackets("[a] [b]"));
    }
}
