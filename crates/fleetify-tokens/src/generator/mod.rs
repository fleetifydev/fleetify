//! From the token files to the two generated ones.

mod json;
mod rust;
mod source;
mod swift;

pub use rust::rust;
pub use source::read;
pub use swift::swift;

/// The first line of both files.
const HEADER: &str =
    "// Written by `cargo run -p fleetify-tokens` from crates/fleetify-tokens/tokens. Don't edit.";

/// `on-primary` as `OnPrimary`.
fn upper_camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for word in name.split('-') {
        // `s11-5` stays apart from `s115`.
        if word.starts_with(|c: char| c.is_ascii_digit())
            && out.ends_with(|c: char| c.is_ascii_digit())
        {
            out.push('_');
        }
        let mut chars = word.chars();
        out.extend(chars.next().map(|c| c.to_ascii_uppercase()));
        out.push_str(chars.as_str());
    }
    out
}

/// What a doc comment says of a token: its note, and the variables that the web UI of
/// 0.4.0 had for it.
fn doc(note: Option<&str>, css: &[String]) -> Option<String> {
    let css = (!css.is_empty()).then(|| {
        let names: Vec<_> = css.iter().map(|name| format!("`{name}`")).collect();
        format!("CSS: {}.", names.join(", "))
    });
    match (note, css) {
        (Some(note), Some(css)) => Some(format!("{note} {css}")),
        (Some(note), None) => Some(note.to_owned()),
        (None, css) => css,
    }
}
