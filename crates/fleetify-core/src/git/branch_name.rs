//! The branch names Fleetify passes to git.

/// Whether `name` is a branch name git accepts, as `git check-ref-format
/// --branch` checks it, and one no git command can take for an option: not
/// empty, no leading `-`, not `HEAD` or `@`, no `..`, `@{`, `//`, control
/// character, space, `~ ^ : ? * [ \`, no leading or trailing `/`, no trailing
/// `.`, and no component that starts with `.` or ends with `.lock`.
pub fn is_valid_branch_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('-')
        || name == "HEAD"
        || name == "@"
        || name.contains("..")
        || name.contains("@{")
        || name.ends_with('.')
    {
        return false;
    }
    if name
        .chars()
        .any(|c| c.is_ascii_control() || " ~^:?*[\\".contains(c))
    {
        return false;
    }
    name.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}
