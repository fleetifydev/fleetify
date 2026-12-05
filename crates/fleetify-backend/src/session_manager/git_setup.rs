//! Giving a new session its worktree and branch.

use super::*;

impl SessionManager {
    /// Faithful with `attach_git_setup` (worktree.py): worktree-on →
    /// `fleet/<slug>-<id>` worktree under `<repo>/.fleetify-worktrees/`,
    /// worktree-off → carved (or reused) `fleet/<slug>-<id>` branch in the
    /// main repo. Failures are non-fatal (parity).
    ///
    /// Init policy on a non-git folder:
    ///   • `use_worktree=true`  → eager init. `ensure_worktree` below
    ///     calls `ensure_git_repo` internally (git init -b main + identity
    ///     + .gitignore + initial commit) and then carves
    ///     `.fleetify-worktrees/<id>/` on the carved `fleet/<slug>-<id>`
    ///     branch. The user explicitly opted in to worktree isolation,
    ///     so materialising it at session-create time honours that
    ///     choice and lets multi-session work in the same folder be
    ///     parallel from the first send.
    ///   • `use_worktree=false` → deferred. Skip every git op here;
    ///     the Create-PR dispatcher (`git::create_pr_via_gh` /
    ///     `ensure_repo_for_link`) materialises init + the first carve
    ///     when the user actually opens a PR. Avoids littering the
    ///     folder with a half-empty repo for sessions that never
    ///     produce a PR.
    /// `checkout_branch`: Git-mode branch pick — worktree-on sessions check
    /// out this branch in the carved worktree instead of an auto `fleet/…`
    /// one (create-time only; the PATCH-upgrade path passes `None`).
    ///
    /// A terminal-linked row (`cli_sessions::is_terminal_linked`), such as
    /// one the poller surfaced, gets nothing here, not even the planned name.
    pub(crate) async fn attach_git_setup(
        &self,
        pool: &SqlitePool,
        session: &Session,
        checkout_branch: Option<&str>,
    ) {
        let is_staff = session.is_fleet();
        if session.project_path.is_empty() || is_staff {
            return;
        }
        // A session that runs in a terminal works in a folder of the user's
        // own, where Fleetify sets up no git and carves no branch
        // (`cli_sessions::linked_folder_in`). So it plans none either: the
        // name would show in the breadcrumb and the preview card as the
        // branch the session is on.
        if crate::services::cli_sessions::is_terminal_linked(session) {
            tracing::info!(
                session_id = %session.id,
                "session.git_setup.skipped (terminal session)"
            );
            return;
        }
        // A server session's files live on the server, out of host git's
        // reach.
        if session.runs_on_server() {
            return;
        }
        // Host git can only act on a host checkout.
        //
        // This is NOT simply "skip when containerised". A `docker-run`
        // session bind-mounts a HOST directory into the container, so its
        // project_path is a real host path and host git is exactly right —
        // that is what makes the container orthogonal to Git rather than
        // mutually exclusive with it. Only `docker-attach` (the files live
        // inside a container we did not create) and unexecutable targets are
        // excluded; there, `git -C docker://…` would be the bug, and even the
        // no-carve branch below would record a branch name for a repo the
        // host cannot see.
        if !session.has_host_workspace() {
            tracing::info!(
                session_id = %session.id,
                project = %session.project_path,
                exec_mode = %session.exec_mode,
                "session.git_setup.skipped (no host workspace)"
            );
            return;
        }
        use crate::services::git::worktree;
        let label = if session.title.trim().is_empty() {
            "session".to_string()
        } else {
            session.title.clone()
        };
        // Worktree OFF: record the planned branch NAME only — never carve a real
        // branch at session-create (spec §5.1 C3). Works in every git state (no
        // .git, git + main, already on a branch, …); the Create-PR dispatcher
        // materialises git + carves `worktree_branch` when the user opens a PR.
        // The name is deterministic from (label, session id), so the displayed
        // name always matches what Create PR will carve.
        if !session.use_worktree {
            let branch = worktree::compute_branch_name(Some(&label), &session.id);
            let _ = sqlx::query("UPDATE sessions SET worktree_branch = ? WHERE id = ?")
                .bind(&branch)
                .bind(&session.id)
                .execute(pool)
                .await;
            tracing::info!(session_id=%session.id, %branch,
                "session.branch.name_recorded (no carve)");
            return;
        }
        // Worktree ON: eager init + carve so multi-session work in the same
        // folder is parallel from the first send. The user explicitly opted in.
        match worktree::ensure_worktree(
            &session.project_path,
            &session.id,
            Some(&label),
            None,
            checkout_branch,
        )
        .await
        {
            Ok((path, branch)) => {
                let _ = sqlx::query(
                    "UPDATE sessions SET worktree_path = ?, worktree_branch = ? \
                     WHERE id = ?",
                )
                .bind(&path)
                .bind(&branch)
                .bind(&session.id)
                .execute(pool)
                .await;
                tracing::info!(session_id=%session.id, %path, %branch,
                    "session.worktree.attached");
            }
            Err(e) => tracing::info!(session_id=%session.id, reason=%e.0,
                "session.git_setup.skipped"),
        }
    }
}
