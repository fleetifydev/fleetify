//! Git's failures that a user needs explained.

/// What git says when a write met a filter it may not run, or when a partial
/// clone couldn't fetch a file it lacks, explained for the user; `None` for
/// any other failure. `stderr` is git's.
pub fn explain_failure(stderr: &str) -> Option<&'static str> {
    if stderr.contains("filter") && stderr.contains("failed") {
        return Some(
            "This repository's own git config sets that filter (git-crypt, or git-lfs \
             at a path of its own, for example), and Fleetify doesn't run commands from \
             a repository's config on its own. Make this change from a terminal, or with \
             an action you start, such as Commit & push.",
        );
    }
    // A partial clone fetches a blob it lacks from its promisor remote.
    if stderr.contains("from promisor remote") {
        return Some(
            "This clone was made without some of its files, which git fetches when it \
             needs them, and git couldn't fetch this one. If Fleetify made the clone of a \
             private repository with an earlier version, update git to 2.36 or newer and \
             open the clone again, or remove it and add it again from its URL.",
        );
    }
    None
}
