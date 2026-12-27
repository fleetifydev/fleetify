//! How a repository is written (`lib/git-url.ts`).

use std::sync::LazyLock;

use regex::Regex;

use crate::js;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is a constant")
}

// JavaScript's `\w` knows no letters but these.
static SCHEME: LazyLock<Regex> = LazyLock::new(|| regex(r"^[a-zA-Z][a-zA-Z0-9+.-]*://(.*)$"));
static OVER_SSH: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^[A-Za-z0-9_.-]+@[A-Za-z0-9_.-]+:(.*)$"));
static WITH_HOST: LazyLock<Regex> = LazyLock::new(|| regex(r"^[A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)+/"));
static SHORT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^[A-Za-z0-9_.][A-Za-z0-9_.-]*/[A-Za-z0-9_.][A-Za-z0-9_.-]*$"));
static CLONED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"[/\\]\.fleetify[/\\]clones[/\\][^/\\]+[/\\]([^/\\]+)[/\\]([^/\\]+)"));

/// What `git clone` takes for `typed`: `owner/repo` is one of GitHub's, and
/// an address without `https://` gets it.
pub fn clone_url(typed: &str) -> String {
    let typed = typed.trim_end_matches(|c| js::is_space(c) || c == '/');
    let typed = js::trim(typed);
    if SCHEME.is_match(typed) || OVER_SSH.is_match(typed) {
        typed.to_owned()
    } else if WITH_HOST.is_match(typed) {
        format!("https://{typed}")
    } else if SHORT.is_match(typed) {
        format!("https://github.com/{typed}")
    } else {
        typed.to_owned()
    }
}

/// Whether `folder` is where the app clones repositories to.
pub fn is_clone(folder: &str) -> bool {
    CLONED.is_match(folder)
}

/// `owner/repo` of an address, or of the folder the app cloned one to.
pub fn owner_and_name(of: &str) -> Option<String> {
    let of = js::trim(of).trim_end_matches('/');
    if let Some(parts) = CLONED.captures(of) {
        return Some(format!("{}/{}", &parts[1], &parts[2]));
    }
    if let Some(parts) = OVER_SSH.captures(of) {
        return first_two(&parts[1]);
    }
    if let Some(parts) = SCHEME.captures(of) {
        return first_two(parts[1].split_once('/')?.1);
    }
    if WITH_HOST.is_match(of) {
        return first_two(of.split_once('/')?.1);
    }
    let short = SHORT.is_match(of);
    short.then(|| of.strip_suffix(".git").unwrap_or(of).to_owned())
}

fn first_two(path: &str) -> Option<String> {
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    Some(format!("{}/{}", parts.next()?, parts.next()?))
}
