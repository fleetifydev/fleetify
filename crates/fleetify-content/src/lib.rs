//! Agent output made ready to draw: the same tree for every native UI, with
//! its links and images checked, math with every letter in its place, and a
//! terminal's screen. No I/O, and no UI
//! framework.

pub mod code;
mod depth;
pub mod diagram;
pub mod directives;
pub mod links;
pub mod markdown;
pub mod math;
mod tables;
pub mod terminal;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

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
