//! How a session's system prompt (an agent template's, or the orchestrator
//! prompt) reaches an agent that has no slot for one: attached to each
//! turn's message. This is the one place the bridges that do so attach it;
//! each keeps its exact format, since it is part of what the model reads.

use serde_json::{json, Value};

/// When a system prompt counts as given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Given {
    /// Any non-empty string.
    NotEmpty,
    /// A string with something besides whitespace.
    NotBlank,
}

fn given(system_prompt: Option<&str>, when: Given) -> Option<&str> {
    system_prompt.filter(|sp| match when {
        Given::NotEmpty => !sp.is_empty(),
        Given::NotBlank => !sp.trim().is_empty(),
    })
}

/// An ACP `session/prompt` content array: the system prompt as a leading
/// text block when given (ACP's `session/new` has no slot for one), then
/// the user's message.
pub(crate) fn acp_blocks(system_prompt: Option<&str>, msg: &str, when: Given) -> Value {
    match given(system_prompt, when) {
        Some(sp) => json!([
            { "type": "text", "text": sp },
            { "type": "text", "text": msg },
        ]),
        None => json!([{ "type": "text", "text": msg }]),
    }
}

/// One string for an agent whose prompt is a single text: the system
/// prompt, `separator`, then the message; the message alone when no system
/// prompt is given.
pub(crate) fn joined_text(
    system_prompt: Option<&str>,
    msg: &str,
    separator: &str,
    when: Given,
) -> String {
    match given(system_prompt, when) {
        Some(sp) => format!("{sp}{separator}{msg}"),
        None => msg.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acp_blocks_put_the_system_prompt_first() {
        assert_eq!(
            acp_blocks(Some("SYS"), "hi", Given::NotEmpty),
            json!([{ "type": "text", "text": "SYS" }, { "type": "text", "text": "hi" }])
        );
        let alone = json!([{ "type": "text", "text": "hi" }]);
        assert_eq!(acp_blocks(None, "hi", Given::NotEmpty), alone);
        assert_eq!(acp_blocks(Some(""), "hi", Given::NotEmpty), alone);
        assert_eq!(acp_blocks(Some(""), "hi", Given::NotBlank), alone);
    }

    #[test]
    fn a_blank_system_prompt_counts_only_where_empty_is_the_test() {
        assert_eq!(
            acp_blocks(Some("  "), "hi", Given::NotEmpty),
            json!([{ "type": "text", "text": "  " }, { "type": "text", "text": "hi" }])
        );
        assert_eq!(
            acp_blocks(Some("  "), "hi", Given::NotBlank),
            json!([{ "type": "text", "text": "hi" }])
        );
        assert_eq!(
            joined_text(Some(" \n"), "hi", "\n\n", Given::NotBlank),
            "hi"
        );
        assert_eq!(
            joined_text(Some(" \n"), "hi", "\n\n", Given::NotEmpty),
            " \n\n\nhi"
        );
    }

    #[test]
    fn joined_text_puts_the_separator_between() {
        assert_eq!(
            joined_text(Some("You are staff."), "hi", "\n\n", Given::NotBlank),
            "You are staff.\n\nhi"
        );
        assert_eq!(joined_text(None, "hi", "\n\n", Given::NotBlank), "hi");
    }
}
