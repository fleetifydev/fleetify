//! The pull requests of a session's repository: how they stand on GitHub, and
//! merging them.
//!
//! What today's app does to the folder as it merges isn't done here. Only what
//! is on GitHub too is let go of, and nothing begins by itself.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_desktop::{git, git_host};
use fleetify_viewmodel::chat::branches::{Strip, WAITS};
use fleetify_viewmodel::chat::pulls::{Doing, Outcome, Pull, Pulls, State, Status};
use fleetify_viewmodel::chat::Outgoing;
use fleetify_viewmodel::github::{Cli, GitHub};
use serde_json::Value;
use tokio::time::sleep;

use super::{is_due, Kept, SessionBranches};
use crate::new_session::check_out;

/// How often GitHub is asked.
const ASKS: Duration = Duration::from_secs(10);
/// How often it is asked while something is awaited, and how long.
const AWAITS: Duration = Duration::from_secs(2);
const RUNS_AGAIN: Duration = Duration::from_secs(30);
const RESOLVES: Duration = Duration::from_secs(5 * 60);
const MERGES: Duration = Duration::from_secs(10);
/// How long a sign-in that GitHub didn't take isn't tried again. The user may
/// have renewed it in a terminal.
const REFUSED: Duration = Duration::from_secs(60);
/// How many pull requests are listed.
const LISTED: u32 = 100;
/// How long git gets to say something about the folder.
pub(super) const SAYS: Duration = Duration::from_secs(8);

/// Tells one sign-in from another: how often the choice changed, and how often
/// one went through.
type SignIn = (usize, usize);

fn sign_in(github: &GitHub) -> SignIn {
    (github.told, github.sign_ins)
}

/// The sign-in to use, as the services call it. `None` without one, and none
/// in it when they are to find out which.
fn method(github: &GitHub) -> Option<Option<&'static str>> {
    if !github.choice.is_on {
        return None;
    }
    if let Some(method) = github.choice.method {
        let is_there = !github.is_known() || github.identity().is_some();
        return is_there.then(|| Some(method.id()));
    }
    let has_cli = matches!(github.cli, Cli::SignedIn(_));
    let has_link = matches!(github.link, Some(Some(_)));
    (has_cli || has_link).then_some(None)
}

/// Whether an answer says that the sign-in isn't good any more.
fn is_lost(said: &Value) -> bool {
    let code = said["code"].as_str().unwrap_or_default();
    ["AUTH_FAILED", "NO_AUTH", "AUTH_EXPIRED"].contains(&code) || git_host::is_auth_failure(said)
}

/// What went wrong, if something did: the service's words, else `failed`.
pub(super) fn trouble(said: &Value, failed: &str) -> Option<String> {
    if said["ok"] == true {
        return None;
    }
    let why = said["error"].as_str().map(str::trim);
    let why = why.filter(|why| !why.is_empty()).unwrap_or(failed);
    Some(why.to_owned())
}

impl SessionBranches {
    /// Shows the pull request `number`.
    pub fn pick_pull(&self, number: u64) {
        self.kept.now.send_modify(|now| {
            now.pulls.picked = Some(number);
            now.pulls.other.take_if(|other| other.number != number);
        });
        self.kept.asks_pulls.notify_one();
    }

    /// Opens the pull request `number` on GitHub, in the user's browser.
    pub fn open_pull(&self, number: u64) {
        let kept = self.kept.clone();
        self.kept.links.runtime.spawn(async move {
            let number = i64::try_from(number).ok();
            let said = git::open_pr(&kept.folder, number).await;
            if let Some(why) = trouble(&said, "The page couldn't be opened.") {
                kept.links.chat.note_error(&why);
            }
        });
    }

    /// Squashes the pull request `number` into its base, if it can be merged.
    /// Its branch goes, if it is the one that the session is on.
    pub fn merge_pull(&self, number: u64) {
        let kept = self.kept.clone();
        let pulls = kept.now.borrow().pulls.clone();
        let Some(status) = pulls.status(number) else {
            return;
        };
        if !pulls.gate(number, kept.is_running()).can_merge || !kept.begin(Doing::Merging(number)) {
            return;
        }
        self.kept.links.runtime.spawn(async move {
            let why = kept.merge(&status).await.err();
            kept.end(why).await;
        });
    }

    /// Takes the pull request `number` out of its draft.
    pub async fn mark_ready(&self, number: u64) -> Result<(), String> {
        let kept = self.kept.clone();
        let marks = async move {
            let said = git_host::host_pr_ready(&kept.folder, None, kept.method(), number).await;
            let why = trouble(&said, "GitHub didn't say why.");
            kept.look_at_pulls().await;
            why.map_or(Ok(()), Err)
        };
        let marked = self.kept.links.runtime.spawn(marks).await;
        marked.unwrap_or_else(|why| Err(why.to_string()))
    }

    /// Has the agent resolve the conflicts of the branch's own pull request, and
    /// merges it once that is done.
    pub fn resolve_pull(&self) {
        let kept = self.kept.clone();
        let status = kept.now.borrow().pulls.of_branch().cloned();
        let Some(status) = status.filter(|status| status.can_resolve() && !kept.is_running())
        else {
            return;
        };
        if kept.only_plans() {
            return kept.links.chat.note_error(
                "Plan mode blocks edits — switch to Accept Edits or Default so the agent can \
                 resolve, then click Resolve & merge.",
            );
        }
        if !kept.begin(Doing::Resolving(status.number)) {
            return;
        }
        kept.links.chat.send(Outgoing {
            text: status.resolving(),
            ..Outgoing::default()
        });
        self.kept.links.runtime.spawn(async move {
            let why = kept.merge_once_resolved(status.number).await.err();
            kept.end(why).await;
        });
    }

    /// Gives the session a new worktree once its branch's pull request is
    /// merged, unless something in the one it has would be lost.
    pub fn start_next_round(&self) {
        let kept = self.kept.clone();
        let now = kept.now.borrow().clone();
        let merged = now.pulls.of_branch();
        let merged = merged.filter(|own| own.state == State::Merged && now.is_worktree);
        let Some(base) = merged.map(|own| own.base.clone()) else {
            return;
        };
        if kept.is_running() || !kept.begin(Doing::Starting) {
            return;
        }
        self.kept.links.runtime.spawn(async move {
            let why = kept.next_round(&base).await.err();
            kept.end(why).await;
        });
    }

    /// Runs the check called `name` of the pull request `number` again, or all
    /// of its that failed.
    pub fn run_again(&self, number: u64, name: Option<&str>) {
        let kept = self.kept.clone();
        let Some(status) = kept.now.borrow().pulls.status(number) else {
            return;
        };
        let checks = status.checks.iter().filter(|check| check.can_run_again());
        let checks = checks.filter(|check| name.is_none_or(|name| check.name == name));
        let names: Vec<_> = checks.clone().map(|check| check.name.clone()).collect();
        let job = checks.clone().find_map(|check| check.job);
        let Some(job) = job else { return };
        let job = name.map(|_| job);
        let runs = status.failed_runs();
        let again = |now: &mut Strip, is_on: bool| {
            for name in &names {
                if is_on {
                    now.pulls.again.insert(name.clone());
                } else {
                    now.pulls.again.remove(name);
                }
            }
        };
        kept.now.send_modify(|now| again(now, true));
        let names = names.clone();
        self.kept.links.runtime.spawn(async move {
            let stored = kept.method();
            let said = match job {
                Some(job) => git_host::host_rerun_check_job(&kept.folder, None, stored, job).await,
                None => git_host::host_rerun_failed_checks(&kept.folder, None, stored, &runs).await,
            };
            match trouble(&said, "GitHub didn't say why.") {
                Some(why) => kept.links.chat.note_error(&format!("Re-run failed: {why}")),
                None => kept.await_checks(number, &names).await,
            }
            kept.now.send_modify(|now| {
                for name in &names {
                    now.pulls.again.remove(name);
                }
            });
        });
    }
}

impl Kept {
    pub(super) fn is_running(&self) -> bool {
        self.links.chat.transcript().snapshot().turn.running
    }

    /// The agent changes no files.
    fn only_plans(&self) -> bool {
        let sessions = self.links.sessions.sessions().snapshot();
        let mut sessions = sessions.0.iter();
        let session = sessions.find(|session| session.id == self.links.chat.session_id());
        session.is_some_and(|session| session.permission_mode == "plan")
    }

    pub(super) fn method(&self) -> Option<&'static str> {
        method(&self.links.github.shown().borrow()).flatten()
    }

    /// Takes on one thing. False while another isn't done.
    pub(super) fn begin(&self, doing: Doing) -> bool {
        self.now.send_if_modified(|now| {
            let is_free = now.pulls.doing.is_none() && now.doing.is_none();
            if is_free {
                now.pulls.doing = Some(doing);
            }
            is_free
        })
    }

    /// Looks at everything once more, and says what went wrong.
    async fn end(self: Arc<Self>, why: Option<String>) {
        self.look_at_branch().await;
        self.look_at_pulls().await;
        self.now.send_modify(|now| now.pulls.doing = None);
        if let Some(why) = why {
            tracing::warn!(%why, "a pull request stays as it is");
            self.links.chat.note_error(&why);
        }
    }

    /// The user may have signed in to GitHub elsewhere, as in a terminal.
    pub(super) fn look_at_account(&self) {
        let is_connected = self.now.borrow().pulls.is_connected;
        let is_wanted = self.links.github.shown().borrow().choice.is_on;
        if !is_connected && is_wanted && is_due(&self.looked) {
            self.links.github.look();
        }
    }

    // ── Asking ──

    /// Asks GitHub again and again, while someone looks and is signed in.
    pub(super) async fn follow_pulls(self: Arc<Self>) {
        let mut github = self.links.github.shown();
        // The CLI may be signed in without the user ever having chosen it.
        if github.borrow().cli == Cli::Unknown {
            is_due(&self.looked);
            self.links.github.look();
        }
        // The sign-in that GitHub didn't take.
        let mut lost: Option<(SignIn, Instant)> = None;
        loop {
            while self.now.receiver_count() == 0 {
                self.asks_pulls.notified().await;
            }
            let is_connected = {
                let github = github.borrow_and_update();
                lost.take_if(|(lost, at)| *lost != sign_in(&github) || at.elapsed() > REFUSED);
                method(&github).is_some() && lost.is_none()
            };
            self.now.send_if_modified(|now| {
                let was = std::mem::replace(&mut now.pulls.is_connected, is_connected);
                if !is_connected {
                    now.pulls = Pulls::default();
                }
                was != is_connected
            });
            if is_connected && !self.look_at_pulls().await {
                lost = Some((sign_in(&github.borrow()), Instant::now()));
                self.links.github.look();
                continue;
            }
            tokio::select! {
                () = sleep(ASKS) => {}
                () = self.asks_pulls.notified() => {}
                changed = github.changed() => if changed.is_err() { return },
            }
        }
    }

    /// Takes how the pull requests stand now. False when the sign-in isn't good
    /// any more.
    pub(super) async fn look_at_pulls(&self) -> bool {
        let before = self.now.borrow().clone();
        if !before.pulls.is_connected {
            return true;
        }
        let stored = self.method();
        let branch = before.git.own_branch().map(str::to_owned);
        let own = async {
            match &branch {
                Some(_) => {
                    Some(git_host::host_get_pr_status(&self.folder, None, stored, None).await)
                }
                None => None,
            }
        };
        let open = git_host::host_list_prs(&self.folder, None, stored, LISTED);
        let (open, own) = tokio::join!(open, own);
        if is_lost(&open) || own.as_ref().is_some_and(is_lost) {
            return false;
        }
        let open = Pull::read_all(&open);
        let mut own = own.map_or(Some(None), |own| Status::read(&own));
        // One sign-in finds only open ones by their branch. What became of the
        // one that was there, GitHub says by its number.
        let had = before.pulls.of_branch();
        if let (Some(None), Some(had), Some(_)) = (&own, had, &branch) {
            let number = Some(had.number);
            let said = git_host::host_get_pr_status(&self.folder, None, stored, number).await;
            own = Status::read(&said).map(|own| own.filter(|own| own.head == had.head));
        }
        self.now.send_if_modified(|now| {
            let had = now.pulls.clone();
            if let Some(open) = open {
                now.pulls.open = open;
            }
            // It may be on another branch by now.
            if now.git.own_branch() == branch.as_deref() {
                // Elsewhere than in a worktree, what was merged is over.
                let is_over = |own: &Status| own.state == State::Merged && !now.is_worktree;
                let own = own.map(|own| own.filter(|own| !is_over(own)));
                // Without an answer it stays as it was known.
                now.pulls.own = own.or(now.pulls.own.take()).or(Some(None));
            }
            now.pulls != had
        });
        self.look_at_other(stored).await;
        true
    }

    /// Asks how the pull request that shows stands, if it isn't the branch's.
    async fn look_at_other(&self, stored: Option<&str>) {
        let number = {
            let now = self.now.borrow();
            let shown = now.pulls.shown(now.is_worktree);
            shown.filter(|number| !now.pulls.is_own(*number))
        };
        let status = match number {
            Some(_) => {
                let said = git_host::host_get_pr_status(&self.folder, None, stored, number).await;
                match Status::read(&said) {
                    Some(status) => status,
                    // What was known stays.
                    None => return,
                }
            }
            None => None,
        };
        self.now.send_if_modified(|now| {
            let is_new = now.pulls.other != status;
            if is_new {
                now.pulls.other = status;
            }
            is_new
        });
    }

    /// Waits until the checks called `names` don't say any more that they
    /// failed, which takes GitHub a moment.
    async fn await_checks(&self, number: u64, names: &[String]) {
        let until = Instant::now() + RUNS_AGAIN;
        while Instant::now() < until {
            sleep(AWAITS).await;
            self.look_at_pulls().await;
            let now = self.now.borrow();
            let own = now.pulls.of_branch();
            let mut known = own.into_iter().chain(now.pulls.other.as_ref());
            let status = known.find(|status| status.number == number);
            let has_failed = status.is_some_and(|status| {
                let mut checks = status.checks.iter();
                checks.any(|check| check.outcome == Outcome::Failed && names.contains(&check.name))
            });
            if !has_failed {
                return;
            }
        }
    }

    // ── Merging ──

    async fn merge(&self, status: &Status) -> Result<(), String> {
        let (stored, number) = (self.method(), status.number);
        if status.is_draft {
            let said = git_host::host_pr_ready(&self.folder, None, stored, number).await;
            if let Some(why) = trouble(&said, "GitHub didn't say why.") {
                return Err(format!("#{number} is still a draft: {why}"));
            }
        }
        let said = git_host::host_merge_pr_only(&self.folder, None, stored, number, "squash").await;
        if let Some(why) = trouble(&said, "Merge failed") {
            return Err(why);
        }
        if !self.is_merged(number).await {
            return Err(format!(
                "GitHub took #{number}, but hasn't merged it yet: it may be in the merge queue. \
                 Nothing changes in the folder."
            ));
        }
        let mut is_own = false;
        let mut is_worktree = false;
        self.now.send_modify(|now| {
            now.pulls.open.retain(|pull| pull.number != number);
            now.pulls.other.take_if(|other| other.number == number);
            is_worktree = now.is_worktree;
            is_own = now.git.branch.as_deref() == Some(&status.head) && now.pulls.is_own(number);
            if let Some(Some(own)) = &mut now.pulls.own {
                if own.number == number {
                    own.state = State::Merged;
                }
            }
        });
        // A worktree goes with the next round, and somebody else's branch isn't
        // the user's to let go of.
        if !is_own || is_worktree {
            return Ok(());
        }
        self.leave_branch(status).await
    }

    /// Whether GitHub says that the pull request is merged, which can take it a
    /// moment. One in a merge queue isn't.
    async fn is_merged(&self, number: u64) -> bool {
        let until = Instant::now() + MERGES;
        loop {
            let stored = self.method();
            let said = git_host::host_get_pr_status(&self.folder, None, stored, Some(number)).await;
            let status = Status::read(&said).flatten();
            if status.is_some_and(|status| status.state == State::Merged) {
                return true;
            }
            if Instant::now() > until {
                return false;
            }
            sleep(AWAITS).await;
        }
    }

    /// Goes from a branch that was merged to its base, as GitHub has it now. The
    /// branch stays on this computer.
    async fn leave_branch(&self, status: &Status) -> Result<(), String> {
        let Status {
            number, head, base, ..
        } = status;
        if self.is_running() {
            return Err(format!(
                "#{number} is merged. The folder stays on {head}, as the agent works there."
            ));
        }
        if let Err(why) = check_out(&self.folder, base).await {
            return Err(format!(
                "#{number} is merged, but the folder stays on {head}: {why}"
            ));
        }
        let said = git::pull_latest(&self.folder, base).await;
        if let Some(why) = trouble(&said, "git didn't say why.") {
            return Err(format!(
                "#{number} is merged, but {base} couldn't be brought up to it: {why}"
            ));
        }
        self.let_go_there(head, base).await;
        Ok(())
    }

    /// Deletes `branch` on GitHub, where it may be gone already, if all of it is
    /// in `base`: somebody may have pushed more, or another may be called so.
    async fn let_go_there(&self, branch: &str, base: &str) {
        for name in [base, branch] {
            let fetched = git::fetch_base(&self.source, name).await;
            if let Some(why) = trouble(&fetched, "git didn't say why.") {
                return tracing::debug!(%why, "a merged branch is gone from GitHub");
            }
        }
        if !brings_nothing(&self.source, &format!("origin/{branch}"), base).await {
            return tracing::warn!("a merged branch has more than was merged, and stays");
        }
        let stored = self.method();
        let said = git_host::host_delete_remote_branch(&self.source, None, stored, branch).await;
        if let Some(why) = trouble(&said, "GitHub didn't say why.") {
            tracing::warn!(%why, "a merged branch stays on GitHub");
        }
    }

    async fn merge_once_resolved(&self, number: u64) -> Result<(), String> {
        let until = Instant::now() + RESOLVES;
        while Instant::now() < until {
            sleep(AWAITS).await;
            let stored = self.method();
            let said = git_host::host_get_pr_status(&self.folder, None, stored, Some(number)).await;
            let Some(Some(status)) = Status::read(&said) else {
                continue;
            };
            if status.state != State::Open {
                return Ok(());
            }
            // GitHub takes a moment to find out after a push.
            let is_known = !matches!(&*status.merging, "" | "UNKNOWN");
            if status.conflicts || !is_known || self.is_running() {
                continue;
            }
            let gate = status.gate();
            if !gate.can_merge {
                return Err(format!(
                    "The conflicts of #{number} are resolved. It isn't merged yet: {}.",
                    gate.reason
                ));
            }
            return self.merge(&status).await;
        }
        Err(
            "Conflict resolution didn't complete — check the agent's output above, then click \
             Merge."
                .to_owned(),
        )
    }

    // ── What comes after ──

    async fn next_round(&self, base: &str) -> Result<(), String> {
        loses_nothing(&self.folder, base).await?;
        if self.is_running() {
            return Err(WAITS.to_owned());
        }
        let session = self.links.chat.session_id().to_owned();
        let started = self.links.client.start_next_round(&session, base).await;
        let started = started.map_err(|error| error.to_string())?;
        self.links.sessions.refresh();
        if !started.removed_branch.is_empty() {
            self.let_go_there(&started.removed_branch, base).await;
        }
        Ok(())
    }
}

/// Checks that everything in the worktree `folder` is in `base` on GitHub, or
/// at least somewhere there: the worktree is about to go.
///
/// # Errors
///
/// When it isn't, with what the user can do.
async fn loses_nothing(folder: &Path, base: &str) -> Result<(), String> {
    let ask = async |args: &[&str]| {
        let (code, said, why) = git::run("git", args, folder, SAYS).await;
        if code == 0 {
            Ok(said.trim().to_owned())
        } else {
            Err(format!("The next round didn't start: {}", why.trim()))
        }
    };
    let changed = ask(&["status", "--porcelain", "--untracked-files=all"]).await?;
    if !changed.is_empty() {
        return Err(
            "The next round takes a new worktree, and this one has changes that aren't committed. \
             Commit and push them, or discard them, and start it again."
                .to_owned(),
        );
    }
    let only_here = ask(&["rev-list", "--count", "HEAD", "--not", "--remotes"]).await?;
    if only_here == "0" {
        return Ok(());
    }
    // The branch may be gone from GitHub, with all of it in the base: then
    // merging it once more changes nothing.
    let fetched = git::fetch_base(folder, base).await;
    if fetched["ok"] == true && brings_nothing(folder, "HEAD", base).await {
        return Ok(());
    }
    Err(
        "The next round takes a new worktree, and this one has commits that aren't on GitHub. \
         Push them, and start it again."
            .to_owned(),
    )
}

/// Whether merging `what` into `base`, as GitHub had it last, would change
/// nothing.
async fn brings_nothing(folder: &Path, what: &str, base: &str) -> bool {
    let there = format!("origin/{base}");
    let tree = format!("{there}^{{tree}}");
    let whole = ["rev-parse", "--verify", "--end-of-options", &tree];
    let whole = git::run("git", &whole, folder, SAYS).await;
    let merged = [
        "merge-tree",
        "--write-tree",
        "--end-of-options",
        &there,
        what,
    ];
    let merged = git::run("git", &merged, folder, SAYS).await;
    whole.0 == 0 && merged.0 == 0 && whole.1.trim() == merged.1.trim()
}
