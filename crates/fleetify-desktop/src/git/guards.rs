//! Checks before git runs: branch names, whose action a PR runs as, a
//! working tree outside the folder, and the repo's own filters.

use super::*;

/// The error envelope for a branch or base name git doesn't take, or would
/// take for an option (see `fleetify_core::git::is_valid_branch_name`);
/// `None` for a good one. The names come from the renderer, and from the
/// repo's own config (`fleetify.baseBranch`).
pub(crate) fn bad_branch_name(name: &str) -> Option<Value> {
    if fleetify_core::git::is_valid_branch_name(name) {
        None
    } else {
        Some(json!({
            "ok": false,
            "error": format!("'{name}' isn't a valid git branch name"),
        }))
    }
}

/// Whose action Create PR's commits, pushes and gh calls run as: the user's
/// for the Create PR button and the PR dialog, Fleetify's for the PR the
/// strip opens on its own.
pub(super) fn pr_profile(user_initiated: bool) -> GitProfile {
    if user_initiated {
        GitProfile::UserAction
    } else {
        GitProfile::Fleetify
    }
}

/// The error envelope when the working tree git uses for `folder` isn't
/// `folder` (or, with `or_above`, a folder that holds it). A repository's
/// `core.worktree` can point git anywhere, and `git add` then stages what it
/// finds there. `None` when it's the folder, or there's no repo yet.
pub(super) async fn foreign_worktree(folder: &Path, or_above: bool) -> Option<Value> {
    let (rc, out, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    if rc != 0 || out.trim().is_empty() {
        return None;
    }
    let top = fleetify_core::canonicalize_or_keep(Path::new(out.trim()));
    let here = fleetify_core::canonicalize_or_keep(folder);
    let fine = if or_above {
        here.starts_with(&top)
    } else {
        here == top
    };
    (!fine).then(|| {
        json!({
            "ok": false,
            "code": "FOREIGN_WORKTREE",
            "error": format!(
                "This repository's git config puts its working tree at {}, not in {}. Fleetify commits nothing from there.",
                top.display(),
                folder.display()
            ),
        })
    })
}

/// The filter of the repo's own (by driver name) a checkout from `HEAD` to
/// `from` in `folder` would need halfway through: one that applies to a file
/// the checkout rewrites, by the attributes of the tree now or of `from`
/// (the checkout applies `from`'s). Deleted files aren't counted: removing
/// one runs no filter. (A changed file in the working tree stops the
/// checkout before it writes anything, and comparing one without its filter
/// would count every file the filter applies to.) `None` when there's none,
/// or the repo has no filter of its own.
pub(super) async fn own_filter_in_the_way(folder: &Path, from: &str) -> Option<String> {
    let drivers = fleetify_core::git::own_filters(Some(folder)).await.ok()?;
    if drivers.is_empty() {
        return None;
    }
    // Paths as diff prints them are the top's, whatever the folder.
    let (rc, top, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    let top = top.trim();
    if rc != 0 || top.is_empty() {
        return None;
    }
    let top = Path::new(top);
    let committed = [
        "diff",
        "--no-relative",
        "--name-only",
        "-z",
        "--diff-filter=d",
        "HEAD",
        "--end-of-options",
        from,
        "--",
    ];
    let (_, rewritten, _) = git(&committed, top).await;
    let mut paths = String::new();
    for path in rewritten.split('\0').filter(|p| !p.is_empty()) {
        paths.push_str(path);
        paths.push('\0');
    }
    if paths.is_empty() {
        return None;
    }
    if let Some(found) = filter_named(top, &paths, &drivers, None).await {
        return Some(found);
    }
    // `from`'s own attributes, read from a scratch index of its tree.
    let (rc, git_dir, _) = git(&["rev-parse", "--absolute-git-dir"], top).await;
    if rc != 0 || git_dir.trim().is_empty() {
        return None;
    }
    let index = Path::new(git_dir.trim()).join(format!(
        "fleetify-carve-index-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let found = filter_named(top, &paths, &drivers, Some((&index, from))).await;
    let _ = std::fs::remove_file(&index);
    found
}

/// The first of `drivers` that `check-attr` names as the filter of one of
/// `paths` (NUL-separated) in `top`: by the working tree's attributes, or,
/// with `tree`, by those of that tree, read into the given scratch index.
async fn filter_named(
    top: &Path,
    paths: &str,
    drivers: &[String],
    tree: Option<(&Path, &str)>,
) -> Option<String> {
    use tokio::io::AsyncWriteExt;
    if let Some((index, from)) = tree {
        let read = ["read-tree", "--end-of-options", from];
        let mut command = fleetify_core::git::tokio_command(Some(top), &read)
            .await
            .ok()?;
        let ok = command
            .env("GIT_INDEX_FILE", index)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .ok()?
            .success();
        if !ok {
            return None;
        }
    }
    let attrs: &[&str] = if tree.is_some() {
        &["check-attr", "--cached", "-z", "--stdin", "filter"]
    } else {
        &["check-attr", "-z", "--stdin", "filter"]
    };
    let mut command = fleetify_core::git::tokio_command(Some(top), attrs)
        .await
        .ok()?;
    if let Some((index, _)) = tree {
        command.env("GIT_INDEX_FILE", index);
    }
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let input = paths.to_owned();
    // Written while git reads it; git answers once stdin closes.
    let write = async move {
        let _ = stdin.write_all(input.as_bytes()).await;
    };
    let (_, out) = tokio::join!(write, child.wait_with_output());
    let out = String::from_utf8_lossy(&out.ok()?.stdout).into_owned();
    // `<path>\0filter\0<value>\0` for each path.
    let fields: Vec<&str> = out.split('\0').collect();
    fields
        .chunks(3)
        .filter(|t| t.len() == 3)
        .find(|t| drivers.iter().any(|d| d == t[2]))
        .map(|t| t[2].to_string())
}
