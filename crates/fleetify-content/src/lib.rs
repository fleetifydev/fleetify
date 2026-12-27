//! Agent output made ready to draw: the same tree for every native UI, with
//! its links and images checked. No I/O, and no UI framework.

mod depth;
pub mod diagram;
pub mod directives;
pub mod links;
pub mod markdown;
mod tables;

/// `$pattern`, compiled once.
macro_rules! regex {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new($pattern).expect("the pattern is well formed")
        });
        &*RE
    }};
}
use regex;
