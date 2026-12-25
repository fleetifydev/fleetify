//! A plugin's changelog, version by version (`lib/changelog.ts`).

use std::sync::LazyLock;

use regex::Regex;

use super::updates::unbracketed;
use crate::js::trim;

/// What a changelog says of one version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Release {
    /// As its maker wrote it, without brackets.
    pub version: String,
    /// "18 Jun 2026", if there is one.
    pub date: Option<String>,
    pub parts: Vec<ReleasePart>,
}

/// The changes of one sort.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleasePart {
    /// "Added", "Fixed" and so on. Empty where they have none.
    pub title: String,
    /// Each in markdown.
    pub items: Vec<String>,
}

/// The versions in `text`, in its order. None where it isn't written as
/// changelogs are.
pub fn releases(text: &str) -> Vec<Release> {
    let mut releases: Vec<Release> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(heading) = line.strip_prefix("## ") {
            releases.push(release(trim(heading)));
            continue;
        }
        // What is before the first version tells of the file itself.
        let Some(release) = releases.last_mut() else {
            continue;
        };
        if let Some(title) = line.strip_prefix("### ") {
            release.parts.push(ReleasePart {
                title: trim(title).to_owned(),
                items: Vec::new(),
            });
        } else if let Some(item) = item(line) {
            if release.parts.is_empty() {
                release.parts.push(ReleasePart::default());
            }
            if let Some(part) = release.parts.last_mut() {
                part.items.push(item.to_owned());
            }
        }
    }
    releases
}

/// What stands behind a list's dash or star.
fn item(line: &str) -> Option<&str> {
    let rest = trim(line).strip_prefix(['-', '*'])?;
    let item = trim(rest);
    (item.len() < rest.len() && !item.is_empty()).then_some(item)
}

fn release(heading: &str) -> Release {
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([0-9]{4})-([0-9]{2})-([0-9]{2})").expect("the pattern is well formed")
    });
    static TAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\s*[-–—]\s*[0-9]{4}-[0-9]{2}-[0-9]{2}.*$").expect("the pattern is well formed")
    });
    let date = DATE.captures(heading).map(|date| {
        let month = date[2].parse().ok().and_then(month);
        match month {
            Some(month) => format!("{} {month} {}", date[3].trim_start_matches('0'), &date[1]),
            None => date[0].to_owned(),
        }
    });
    let version = trim(unbracketed(trim(&TAIL.replace(heading, "")))).to_owned();
    Release {
        version,
        date,
        parts: Vec::new(),
    }
}

fn month(number: usize) -> Option<&'static str> {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    months.get(number.checked_sub(1)?).copied()
}
