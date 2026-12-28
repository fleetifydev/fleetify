//! The rules of JavaScript the ported logic leans on, where Rust's differ.

use serde_json::Value;

/// What `String.prototype.trim` takes off: Unicode's space separators, the
/// line ends, tabs and the byte order mark. Rust's `trim` leaves the last and
/// takes U+0085, which JavaScript keeps.
pub(crate) fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub(crate) fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// `String.prototype.length`: UTF-16 units.
pub(crate) fn len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, units)`. A character the cut falls inside is left out: Rust has
/// no half of one.
pub(crate) fn head(s: &str, units: usize) -> &str {
    let mut taken = 0;
    for (at, c) in s.char_indices() {
        taken += c.len_utf16();
        if taken > units {
            return &s[..at];
        }
    }
    s
}

/// `s.slice(-units)`, as [`head`].
pub(crate) fn tail(s: &str, units: usize) -> &str {
    let mut taken = 0;
    for (at, c) in s.char_indices().rev() {
        taken += c.len_utf16();
        if taken > units {
            return &s[at + c.len_utf8()..];
        }
    }
    s
}

/// `s` with its first letter in upper case.
pub(crate) fn capitalised(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `String(value ?? "")`.
pub(crate) fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match n.as_f64() {
            // A whole number has no fraction to show.
            Some(f) if !n.is_i64() && !n.is_u64() && f.fract() == 0.0 && f.abs() < 1e21 => {
                format!("{f:.0}")
            }
            _ => n.to_string(),
        },
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}
