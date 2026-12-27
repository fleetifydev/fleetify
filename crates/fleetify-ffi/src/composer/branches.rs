//! The branches under the composer, and the menus to change them.

use std::sync::Arc;

use fleetify_client::protocol::Session;
use fleetify_host::branches::{folder_of, Links, Made, Review, SessionBranches, Written};
use fleetify_host::introduction;
use fleetify_viewmodel::chat::branches::{
    cut_in_the_middle, place, Branch, Doing, GitKey, Place, PushQuestion, Side, Strip, WAITS,
};

use fleetify_viewmodel::chat::pulls::{Asking, Button, Look, Status, Tally};

use super::state::{
    MakingPull, MergeAsking, MergedPull, PullButton, PullCheck, PullChecks, PullChip, PullCluster,
    PullRow, SyncButton, WorkBranch, WorkBranchMenu, WorkBranchRow, WorkCounts, WorkPlace,
    WorkPulls,
};
use super::{Composer, ComposerUpdates, Now};

/// How many letters of a branch show.
const LETTERS: usize = 32;

#[uniffi::export]
impl Composer {
    /// Opens the menu of a branch.
    pub fn open_branches(&self, side: Side) {
        self.now().with_branches(|branches| branches.open(side));
    }

    pub fn close_branches(&self) {
        self.now().with_branches(SessionBranches::close);
    }

    /// Checks the branch `name` out.
    pub fn switch_branch(&self, name: &str) {
        self.now().change_branches(|branches| branches.switch(name));
    }

    /// Makes a branch for the session, and checks it out.
    pub fn create_branch(&self) {
        let now = self.now();
        let title = now.session().map(|session| session.title.clone());
        let title = title.unwrap_or_default();
        now.change_branches(|branches| branches.create(&title));
    }

    /// Has the repository's branches come from the one called `name`.
    pub fn pin_base(&self, name: &str) {
        self.now().with_branches(|branches| branches.pin(name));
    }

    /// Brings the base up to its remote.
    pub fn sync_base(&self) {
        self.now().change_branches(SessionBranches::sync);
    }

    /// Shows another pull request.
    pub fn pick_pull(&self, number: u64) {
        self.now()
            .with_branches(|branches| branches.pick_pull(number));
    }

    /// Opens the pull request in the user's browser.
    pub fn open_pull(&self, number: u64) {
        self.now()
            .with_branches(|branches| branches.open_pull(number));
    }

    /// Merges the pull request, which the user was asked about.
    pub fn merge_pull(&self, number: u64) {
        self.now()
            .with_branches(|branches| branches.merge_pull(number));
    }

    /// Has the agent resolve the conflicts of the branch's own first.
    pub fn resolve_pull(&self) {
        self.now().with_branches(SessionBranches::resolve_pull);
    }

    /// Gives the session a new worktree, once its branch was merged.
    pub fn start_next_round(&self) {
        self.now().with_branches(SessionBranches::start_next_round);
    }

    /// Makes a pull request for the branch, which the user was asked about.
    pub fn make_pull(&self) {
        self.now().with_branches(SessionBranches::make_pull);
    }

    /// For the dialog in which the user writes one. `None` when there is nothing
    /// to make one of.
    pub fn pull_form(&self) -> Option<Arc<PullForm>> {
        let now = self.now();
        let branches = now.branches.clone()?;
        let (making, title) = branches.making()?;
        Some(Arc::new(PullForm {
            branches,
            head: making.head,
            base: making.base,
            commits: making.commits,
            title,
        }))
    }

    /// For the dialog with what an agent says of the branch's changes. `None`
    /// without a folder here.
    pub fn review_form(&self) -> Option<Arc<ReviewForm>> {
        let branches = self.now().branches.clone()?;
        Some(Arc::new(ReviewForm { branches }))
    }

    /// Runs one check of the pull request again, or all that failed.
    pub fn run_again(&self, number: u64, check: Option<String>) {
        self.now()
            .with_branches(|branches| branches.run_again(number, check.as_deref()));
    }

    /// Brings the branch up to its base, where that needs no merge.
    pub fn pull_base(&self) {
        self.now().change_branches(SessionBranches::pull_base);
    }

    /// What the user is to agree to before `commit_and_push`.
    pub fn push_question(&self) -> Option<PushQuestion> {
        let branches = self.now().branches.clone()?;
        let question = branches.now().git.push_question();
        if question.is_none() {
            let why = "There is no branch here that could be pushed.";
            self.links.chat.note_error(why);
        }
        question
    }

    pub fn commit_and_push(&self) {
        self.now().with_branches(SessionBranches::commit_and_push);
    }

    /// Opens the page of the branch's pull request.
    pub fn open_pull_page(&self) {
        self.now().with_branches(SessionBranches::open_page);
    }

    /// The pull request to ask about before it is merged. The chat says why there
    /// is none.
    pub fn merges(&self) -> Option<u64> {
        let now = self.now();
        let branches = now.branches.clone()?;
        let look = Look::of(&branches.now(), now.session()?, now.seen.turn.running);
        let merges = look.merges();
        if let Err(why) = &merges {
            self.links.chat.note_error(why);
        }
        merges.ok()
    }

    /// The app is in front again: the branches may be others.
    pub fn look_at_branches(&self) {
        self.now().with_branches(SessionBranches::look_again);
    }
}

/// Has an agent review what a session's branch changes.
#[derive(uniffi::Object)]
pub struct ReviewForm {
    branches: Arc<SessionBranches>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum Reviewed {
    /// In Markdown, by this agent.
    Written {
        text: String,
        by: String,
    },
    Not {
        why: String,
    },
}

#[uniffi::export]
impl ReviewForm {
    /// What the changes are compared with.
    pub fn base(&self) -> String {
        self.branches.base()
    }

    pub async fn review(&self) -> Reviewed {
        match self.branches.review().await {
            Ok(Review { text, by }) => Reviewed::Written { text, by },
            Err(why) => Reviewed::Not { why },
        }
    }
}

/// A pull request that the user writes.
#[derive(uniffi::Object)]
pub struct PullForm {
    branches: Arc<SessionBranches>,
    head: String,
    base: String,
    commits: Option<String>,
    title: String,
}

/// What became of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PullMade {
    Made { number: u64, url: String },
    Not { why: String },
}

/// What the agent wrote for it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PullWritten {
    Written { title: String, body: String },
    Not { why: String },
}

#[uniffi::export]
impl PullForm {
    pub fn head(&self) -> String {
        self.head.clone()
    }

    pub fn base(&self) -> String {
        self.base.clone()
    }

    /// What happens to the folder, if something does.
    pub fn commits(&self) -> Option<String> {
        self.commits.clone()
    }

    /// What it is called unless the user says.
    pub fn title(&self) -> String {
        self.title.clone()
    }

    /// Has the session's agent write a title and a description.
    pub async fn write(&self) -> PullWritten {
        match self.branches.write_pull().await {
            Ok((title, body)) => PullWritten::Written { title, body },
            Err(why) => PullWritten::Not { why },
        }
    }

    pub async fn make(&self, title: String, body: String, is_draft: bool) -> PullMade {
        let written = Written {
            title,
            body,
            is_draft,
        };
        match self.branches.make_written(written).await {
            Ok(Made { number, url }) => PullMade::Made { number, url },
            Err(why) => PullMade::Not { why },
        }
    }
}

impl Now {
    fn with_branches(&self, act: impl FnOnce(&SessionBranches)) {
        if let Some(branches) = &self.branches {
            act(branches);
        }
    }

    /// The files of an agent that works don't change under it.
    fn change_branches(&self, act: impl FnOnce(&SessionBranches)) {
        if !self.seen.turn.running {
            self.with_branches(act);
        }
    }

    /// Follows the branches of the session's folder, which may be another.
    pub(super) fn follow_branches(&mut self) {
        // Fleet works in no folder of the user's.
        let session = self.session().filter(|_| self.links.map.is_none());
        let folder = session.and_then(folder_of);
        let known = self.branches.as_deref().map(SessionBranches::folder);
        if folder.as_deref() == known {
            return;
        }
        let links = Links {
            chat: self.links.chat.clone(),
            sessions: self.links.sessions.clone(),
            client: self.links.client.clone(),
            github: self.links.github.clone(),
            services: self.links.services.clone(),
            runtime: self.links.runtime.clone(),
        };
        self.branches = session.and_then(|session| SessionBranches::of(session, links));
        self.door.other_branches.notify_one();
    }

    /// The branches the session works on.
    pub(super) fn place(&self) -> Option<WorkPlace> {
        let session = self.session().filter(|_| self.links.map.is_none())?;
        // Until something was said there is a row for it over the composer.
        let chat = self.links.chat.transcript().snapshot();
        if introduction::is_unset(session, &chat, &self.links.remembered) {
            return None;
        }
        // One whose folder isn't on this computer has none to show.
        let strip = self.branches.as_ref()?.now();
        let shown = |branch: Branch| WorkBranch {
            short: cut_in_the_middle(&branch.name, LETTERS),
            name: branch.name,
            is_faint: branch.is_faint,
        };
        let (own, base) = match place(session, &strip.git)? {
            Place::Base(base) => (None, base),
            Place::Own { branch, base } => (Some(branch), base),
        };
        // One that isn't started picks its branch over the composer.
        let is_started = !self.is_draft();
        let is_free = !self.seen.turn.running;
        let has_menus = is_started && strip.git.has_menus();
        Some(WorkPlace {
            own: own.map(shown),
            base: shown(base),
            is_worktree: strip.is_worktree,
            has_menus,
            counts: strip.counts().filter(|_| is_started).map(counted),
            sync: strip.sync().filter(|_| is_started).map(|sync| SyncButton {
                hint: if is_free { sync.hint } else { WAITS.to_owned() },
                says: sync.says,
                is_running: sync.is_running,
                is_enabled: is_free && strip.doing.is_none(),
            }),
            menu: menu(&strip, is_free).filter(|_| has_menus),
            pulls: pulls(&strip, is_started.then_some(session), !is_free),
        })
    }
}

fn counted((plus, minus): (u64, u64)) -> WorkCounts {
    WorkCounts {
        added: (plus > 0).then(|| format!("+{plus}")),
        removed: (minus > 0).then(|| format!("−{minus}")),
        hint: format!("{plus} lines added, {minus} removed. Open the changes"),
    }
}

fn pulls(strip: &Strip, session: Option<&Session>, is_running: bool) -> WorkPulls {
    let look = session.map(|session| Look::of(strip, session, is_running));
    let look = look.unwrap_or_default();
    let button = |button: Button| PullButton {
        says: button.says,
        hint: button.hint,
        is_busy: button.is_busy,
        can_press: button.can_press,
    };
    WorkPulls {
        chip: look.chip.map(|chip| PullChip {
            number: chip.number,
            standing: chip.standing,
            word: chip.standing.word().to_owned(),
            hint: chip.hint,
        }),
        rows: look
            .rows
            .into_iter()
            .map(|row| PullRow {
                number: row.number,
                name: row.name,
                is_draft: row.is_draft,
                standing: row.standing,
                is_shown: row.is_shown,
            })
            .collect(),
        is_checking: look.is_checking,
        cluster: look.cluster.map(|cluster| PullCluster {
            number: cluster.number,
            checks: cluster
                .tally
                .and_then(|tally| Some((tally, strip.pulls.status(cluster.number)?)))
                .map(|(tally, status)| checks(tally, &status)),
            button: button(cluster.button),
            resolves: cluster.resolves,
            asking: Asking::of(strip, cluster.number).map(|asking| MergeAsking {
                branches: format!("{} → {}", asking.head, asking.base),
                title: asking.title,
                name: asking.name,
                says: asking.says,
                agrees: asking.agrees.to_owned(),
            }),
        }),
        merged: look.merged.map(|merged| MergedPull {
            number: merged.number,
            starts: merged.starts.map(button),
        }),
        closed: look.closed,
        reviewer: look.reviewer,
        making: look.making.map(|making| MakingPull {
            branches: format!("{} → {}", making.head, making.base),
            has_more: making.has_more,
            says: making.says,
            button: button(making.button),
        }),
    }
}

fn checks(tally: Tally, status: &Status) -> PullChecks {
    let all = status.checks.iter().map(|check| PullCheck {
        name: check.name.clone(),
        outcome: check.outcome,
        url: check.url.clone(),
        can_run_again: check.can_run_again(),
    });
    PullChecks {
        passed: tally.passed,
        failed: tally.failed,
        running: tally.running,
        done: tally.done(),
        title: tally.title(),
        all: all.collect(),
        page: status.checks_page(),
        can_run_again: !status.failed_runs().is_empty(),
    }
}

fn menu(strip: &Strip, is_free: bool) -> Option<WorkBranchMenu> {
    let menu = strip.menu.as_ref()?;
    let rows = strip.rows().map(|rows| {
        let rows = rows.into_iter().map(|row| WorkBranchRow {
            is_base: strip.git.base.as_ref() == Some(&row.name),
            name: row.name,
            is_current: row.is_current,
            is_coming: row.is_coming,
            pull: row.pull,
        });
        rows.collect()
    });
    Some(WorkBranchMenu {
        side: menu.side,
        title: menu.side.title().to_owned(),
        rows,
        empty: menu.side.empty().to_owned(),
        trouble: menu.trouble.clone(),
        waits: (!is_free).then(|| WAITS.to_owned()),
        is_busy: strip.doing.is_some(),
        is_creating: strip.doing == Some(Doing::Creating),
    })
}

impl ComposerUpdates {
    /// Has the composer looked at whenever its branches are others, for as long
    /// as it is there.
    pub(super) async fn follow_branches(composer: std::sync::Weak<Composer>) {
        loop {
            let Some(shown) = composer.upgrade() else {
                return;
            };
            let (door, branches) = {
                let now = shown.now();
                (now.door.clone(), now.branches.clone())
            };
            drop(shown);
            let mut strip = branches.as_ref().map(|branches| branches.watch());
            drop(branches);
            loop {
                let changed = async {
                    match &mut strip {
                        Some(strip) => strip.changed().await.is_ok(),
                        None => false,
                    }
                };
                tokio::select! {
                    true = changed => door.knock(),
                    () = door.other_branches.notified() => break,
                }
            }
        }
    }
}

/// What the key with this letter does with git, together with Shift and Command.
#[uniffi::export]
pub fn git_key(letter: &str) -> Option<GitKey> {
    GitKey::of(letter)
}
