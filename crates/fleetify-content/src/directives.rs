//! What a chat hides from a message's text: the directives Fleet writes for
//! the backend, the context blocks and tags the app adds for the model, and a
//! directive that is still streaming in. Only what is shown changes; the
//! message keeps its text.

use crate::regex;

/// Every directive written as `[[NAME:…]]`, to hide one that is still
/// streaming in.
const NAMES: [&str; 8] = [
    "DISPATCH",
    "DIRECT_DISPATCH",
    "READ_AGENT",
    "STOP",
    "RESTART",
    "SPAWN",
    "REMEMBER_USER",
    "ASK",
];

const DIRECT_DISPATCH: &str = r"(?i)\[\[DIRECT_DISPATCH:[a-f0-9-]+\|[^\]]+\]\]";
const REMEMBER: &str = r"(?is)\[\[REMEMBER_USER:.*?\]\]";
const SPAWN: &str = r"(?is)\[\[SPAWN:.*?\]\]";
const SPAWN_OPEN: &str = r"(?is)\[\[SPAWN:.*$";

fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// `text` with no more than one blank line in a row, which taking a block out
/// can leave.
fn closed_up(text: &str) -> String {
    regex!(r"\n{3,}").replace_all(text, "\n\n").into_owned()
}

/// A user's message as they wrote it: without the context the app added for
/// the model.
pub fn clean_user_text(text: &str) -> String {
    let text = regex!(r"(?m)(?:\n+---\n+)?\[FLEET STATUS(?s:.*?)\[END STATUS\][\s\u{feff}]*$")
        .replace(text, "");
    let text = regex!(r"(?s)\[AGENT CONTEXT:.*?\[END CONTEXT\]\n*").replace_all(&text, "");
    let text = regex!(r"(?s)\[RECALL CONTEXT.*?\[END RECALL CONTEXT\]\n*").replace_all(&text, "");
    let text = regex!(r"^\[Auto-planner routed[^\]]*\][\s\u{feff}]*").replace(&text, "");
    let text = regex!(r"(?i)^\[AUTO MODE\][\s\u{feff}]*").replace(&text, "");
    let text = regex!(DIRECT_DISPATCH).replace_all(&text, "");
    let text = regex!(REMEMBER).replace_all(&text, "");
    let tag = regex!(r"(?i)^\[fleet:(?:compaction|enhance-prompt|auto-intro)\][\s\u{feff}]*");
    trimmed(&closed_up(&tag.replace(&text, ""))).to_owned()
}

/// A reply without the directives it carries, whole or cut off at its end.
pub fn strip_directives(text: &str) -> String {
    if !text.contains("[[") {
        return closed_up(text);
    }
    let patterns = [
        regex!(r"(?i)\[\[READ_AGENT:[a-f0-9-]+\|[0-9]+\]\]"),
        regex!(r"(?i)\[\[(?:STOP|RESTART):[a-f0-9-]+\]\]"),
        regex!(DIRECT_DISPATCH),
        regex!(r"(?i)\[\[DISPATCH:[^\]]+\]\]"),
        regex!(SPAWN),
        regex!(SPAWN_OPEN),
        regex!(r"(?is)\[\[ASK\]\].*?\[\[/ASK\]\]"),
        regex!(r"(?is)\[\[ASK\]\].*$"),
        regex!(REMEMBER),
        regex!(r"(?is)\[\[REMEMBER_USER:.*$"),
    ];
    let mut text = text.to_owned();
    for pattern in patterns {
        if pattern.is_match(&text) {
            text = pattern.replace_all(&text, "").into_owned();
        }
    }
    closed_up(&text)
}

/// A reply that is still streaming in, with no directive in it: not a whole
/// one, nor the start of one.
pub fn strip_streaming(text: &str) -> String {
    let text = strip_directives(text);
    let text = regex!(r"(?i)\[\[DISPATCH:[a-f0-9-]+\|[^\]]+\]\]").replace_all(whole(&text), "");
    trimmed(&closed_up(&text)).to_owned()
}

/// `text` without the directive it ends in the middle of, or the `[` that may
/// open one.
fn whole(text: &str) -> &str {
    let Some(at) = text.rfind("[[") else {
        return text.strip_suffix('[').unwrap_or(text);
    };
    let tail = &text[at + 2..];
    if tail.contains("]]") {
        return text;
    }
    let directive = match tail.split_once(':') {
        Some((name, _)) => NAMES.contains(&name.to_uppercase().as_str()),
        None => {
            let name = tail.to_uppercase();
            NAMES.iter().any(|known| known.starts_with(&name))
        }
    };
    if directive {
        &text[..at]
    } else {
        text
    }
}

/// How many agents a streaming reply is creating: its spawn directives, with
/// the one still coming in.
pub fn count_spawns(text: &str) -> usize {
    let rest = regex!(SPAWN).replace_all(text, "");
    let open = regex!(SPAWN_OPEN).is_match(&rest);
    regex!(SPAWN).find_iter(text).count() + usize::from(open)
}

/// `text` with its double brackets turned into lookalikes, so that nothing in
/// it reads as a directive. For what an agent or a project names, before it
/// goes into Fleet's prompt.
pub fn neutralize(text: &str) -> String {
    text.replace("[[", "⟦").replace("]]", "⟧")
}
