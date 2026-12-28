//! The pull requests under the composer: which is shown, how it stands, and
//! what can be done with it (`git/pr-switcher-chip.tsx`, `git/merge-gate.ts`,
//! `git/pr-checks-popover.tsx`).

use std::collections::HashSet;

use fleetify_client::protocol::Session;
use serde_json::Value;

use super::branches::{place, Place, Strip, WAITS};

/// An open pull request of the repository, as the list has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    /// The branch it is from.
    pub head: String,
    pub is_draft: bool,
    pub conflicts: bool,
    /// Not every sign-in lists it.
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Open,
    Merged,
    Closed,
}

/// How a pull request stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub number: u64,
    pub url: Option<String>,
    pub title: String,
    pub state: State,
    pub is_draft: bool,
    pub head: String,
    pub base: String,
    pub conflicts: bool,
    /// What GitHub says of merging it, by the rules of the branch.
    pub merging: String,
    /// The lines that it adds and takes away, where GitHub said that.
    pub lines: Option<(u64, u64)>,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub outcome: Outcome,
    pub url: Option<String>,
    /// The workflow's run it is of, and its job there, if it can run again.
    pub run: Option<u64>,
    pub job: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "CheckOutcome")
)]
pub enum Outcome {
    Passed,
    Failed,
    Running,
}

/// How many checks passed, failed and still run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub passed: usize,
    pub failed: usize,
    pub running: usize,
}

impl Tally {
    pub fn total(self) -> usize {
        self.passed + self.failed + self.running
    }

    /// The part of them that is done.
    pub fn done(self) -> f32 {
        let total = self.total().max(1);
        #[expect(clippy::cast_precision_loss, reason = "a few dozen at most")]
        let part = (self.passed + self.failed) as f32 / total as f32;
        part
    }

    pub fn title(self) -> String {
        let more = |count: usize, word: &str| match count {
            0 => String::new(),
            count => format!(", {count} {word}"),
        };
        format!(
            "CI checks: {} passed{}{}",
            self.passed,
            more(self.failed, "failing"),
            more(self.running, "running")
        )
    }
}

/// How a pull request is called in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "PullStanding")
)]
pub enum Standing {
    Draft,
    Failing,
    Conflict,
    Pending,
    Open,
}

impl Standing {
    pub fn word(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Failing => "Failing",
            Self::Conflict => "Conflict",
            Self::Pending => "Pending",
            Self::Open => "Open",
        }
    }
}

/// Whether it can be merged, and what there is to say about that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    pub can_merge: bool,
    pub reason: String,
}

/// What is being done with one. There is only one thing at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    Merging(u64),
    /// The agent resolves its conflicts, and then it is merged.
    Resolving(u64),
    /// A new worktree is made for what comes after it.
    Starting,
    /// One is made for the session's branch.
    Making,
}

/// What is known of the pull requests of a session's repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pulls {
    /// The user is signed in to GitHub, and lets Fleetify use that.
    pub is_connected: bool,
    pub open: Vec<Pull>,
    /// The one of the session's branch. `None` until it is known, or known not
    /// to be there.
    pub own: Option<Option<Status>>,
    /// The one that the user picked.
    pub picked: Option<u64>,
    /// How the one that shows stands, if it isn't the branch's.
    pub other: Option<Status>,
    /// The checks that were started again a moment ago, and don't say so yet.
    pub again: HashSet<String>,
    pub doing: Option<Doing>,
}

impl Pull {
    /// Reads the list. `None` when there was no answer.
    pub fn read_all(said: &Value) -> Option<Vec<Self>> {
        let all = said["prs"].as_array().filter(|_| said["ok"] == true)?;
        let read = |pull: &Value| {
            Some(Self {
                number: pull["number"].as_u64()?,
                head: text(pull, "headRefName").unwrap_or_default(),
                is_draft: pull["isDraft"] == true,
                conflicts: pull["mergeable"] == "CONFLICTING",
                title: text(pull, "title"),
            })
        };
        Some(all.iter().filter_map(read).collect())
    }
}

impl Status {
    /// Reads one. `None` when there was no answer, and without one in it when
    /// there is none.
    pub fn read(said: &Value) -> Option<Option<Self>> {
        if said["ok"] != true {
            return None;
        }
        let pull = &said["pr"];
        let Some(number) = pull["number"].as_u64() else {
            return Some(None);
        };
        let upper = |key: &str| pull[key].as_str().unwrap_or_default().to_uppercase();
        let merging = upper("mergeStateStatus");
        let runs = pull["checks"]["runs"].as_array();
        Some(Some(Self {
            number,
            url: text(pull, "url"),
            title: text(pull, "title").unwrap_or_default(),
            state: match &*upper("state") {
                "MERGED" => State::Merged,
                "CLOSED" => State::Closed,
                _ => State::Open,
            },
            is_draft: pull["isDraft"] == true,
            head: text(pull, "headRefName").unwrap_or_default(),
            base: text(pull, "baseRefName").unwrap_or_else(|| "main".to_owned()),
            conflicts: upper("mergeable") == "CONFLICTING" || merging == "DIRTY",
            merging,
            lines: pull["additions"].as_u64().zip(pull["deletions"].as_u64()),
            checks: runs.into_iter().flatten().map(Check::read).collect(),
        }))
    }

    pub fn tally(&self) -> Tally {
        let count = |outcome| {
            let checks = self.checks.iter();
            checks.filter(|check| check.outcome == outcome).count()
        };
        Tally {
            passed: count(Outcome::Passed),
            failed: count(Outcome::Failed),
            running: count(Outcome::Running),
        }
    }

    pub fn gate(&self) -> Gate {
        let Self { number, base, .. } = self;
        let no = |reason: String| Gate {
            can_merge: false,
            reason,
        };
        let yes = |reason: String| Gate {
            can_merge: true,
            reason,
        };
        let tally = self.tally();
        let held = || {
            let checks = |count: usize| if count == 1 { "check" } else { "checks" };
            let Tally {
                failed, running, ..
            } = tally;
            no(if failed > 0 {
                format!("{failed} {} failing", checks(failed))
            } else if running > 0 {
                format!("Waiting on {running} {} to pass", checks(running))
            } else {
                "Blocked by branch protection — review required".to_owned()
            })
        };
        if self.conflicts {
            let reason = "Has merge conflicts — resolve on GitHub or rebase locally";
            return no(reason.to_owned());
        }
        match &*self.merging {
            "BLOCKED" => return held(),
            "BEHIND" => {
                return no(format!("Branch is behind {base} — update required"));
            }
            _ => {}
        }
        // Whether a check has to pass isn't known of a draft, nor while GitHub
        // still finds out.
        let is_clear = matches!(&*self.merging, "CLEAN" | "HAS_HOOKS" | "UNSTABLE");
        if tally.failed > 0 && (self.is_draft || !is_clear) {
            return held();
        }
        if self.is_draft {
            return yes(format!(
                "Mark #{number} ready for review and squash + merge into {base}"
            ));
        }
        yes(format!("Squash + merge #{number} into {base}"))
    }

    /// The agent can do something about why it can't be merged.
    pub fn can_resolve(&self) -> bool {
        self.state == State::Open && self.conflicts && self.tally().failed == 0
    }

    /// The runs of the workflows that have a check that failed.
    pub fn failed_runs(&self) -> Vec<u64> {
        let failed = self.checks.iter().filter(|check| check.can_run_again());
        let mut runs: Vec<_> = failed.filter_map(|check| check.run).collect();
        runs.sort_unstable();
        runs.dedup();
        runs
    }

    /// The page with its checks.
    pub fn checks_page(&self) -> Option<String> {
        let url = self.url.as_deref()?;
        Some(format!("{}/checks", url.trim_end_matches('/')))
    }

    /// What the agent is asked to do about the conflicts. It isn't to merge it:
    /// the app does, as the user who is signed in.
    pub fn resolving(&self) -> String {
        let Self { number, base, .. } = self;
        format!(
            "The current branch has merge conflicts with `{base}` that are blocking PR #{number}.\n\
             \n\
             Please resolve them directly in this repository:\n\
             1. `git fetch origin`\n\
             2. Merge the base in: `git merge origin/{base}` (use a rebase if that's cleaner for \
             this history).\n\
             3. Resolve every conflict, preserving the intent of both sides — don't discard either \
             branch's changes. If two changes are genuinely incompatible, prefer the \
             safer/more-complete one and say so.\n\
             4. Stage the resolved files and commit (e.g. \"Merge {base} and resolve conflicts\").\n\
             5. `git push`.\n\
             \n\
             Once the push lands, PR #{number} becomes mergeable and Fleetify will complete the \
             squash-merge. Don't change unrelated code."
        )
    }
}

impl Check {
    fn read(said: &Value) -> Self {
        Self {
            name: text(said, "name").unwrap_or_else(|| "check".to_owned()),
            outcome: match said["bucket"].as_str() {
                Some("passing") => Outcome::Passed,
                Some("failing") => Outcome::Failed,
                _ => Outcome::Running,
            },
            url: text(said, "url"),
            run: said["runId"].as_u64(),
            job: said["jobId"].as_u64(),
        }
    }

    pub fn can_run_again(&self) -> bool {
        self.outcome == Outcome::Failed && self.job.is_some()
    }
}

impl Pulls {
    /// The one of the session's branch, whatever became of it.
    pub fn of_branch(&self) -> Option<&Status> {
        self.own.as_ref()?.as_ref().filter(|_| self.is_connected)
    }

    /// The one that shows: what the user picked, else the branch's own, else
    /// the newest. A worktree shows only its own.
    pub fn shown(&self, is_worktree: bool) -> Option<u64> {
        if !self.is_connected {
            return None;
        }
        let own = self.of_branch().filter(|own| own.state == State::Open);
        let own = own.map(|own| own.number);
        if is_worktree {
            return own;
        }
        let is_open = |number: &u64| self.open.iter().any(|pull| pull.number == *number);
        let picked = self.picked.filter(is_open);
        picked
            .or(own)
            .or_else(|| self.open.first().map(|pull| pull.number))
    }

    /// How the one numbered `number` stands, as far as that is known.
    pub fn status(&self, number: u64) -> Option<Status> {
        let known = [self.of_branch(), self.other.as_ref()];
        let mut known = known.into_iter().flatten();
        let mut status = known.find(|status| status.number == number)?.clone();
        for check in &mut status.checks {
            if self.again.contains(&check.name) {
                check.outcome = Outcome::Running;
            }
        }
        Some(status)
    }

    /// Whether the one numbered `number` is the session's branch's.
    pub fn is_own(&self, number: u64) -> bool {
        self.of_branch().is_some_and(|own| own.number == number)
    }

    /// What the one in the list is called in a word.
    pub fn standing(&self, pull: &Pull) -> Standing {
        let status = self.status(pull.number);
        let tally = status.as_ref().map(Status::tally).unwrap_or_default();
        let conflicts = status.map_or(pull.conflicts, |status| status.conflicts);
        if pull.is_draft {
            Standing::Draft
        } else if tally.failed > 0 {
            Standing::Failing
        } else if conflicts {
            Standing::Conflict
        } else if tally.running > 0 {
            Standing::Pending
        } else {
            Standing::Open
        }
    }

    /// The open one that is from `branch`.
    pub fn from(&self, branch: &str) -> Option<u64> {
        let mut open = self.open.iter().filter(|_| self.is_connected);
        open.find(|pull| pull.head == branch)
            .map(|pull| pull.number)
    }

    /// Whether the one numbered `number` can be merged now, and why not.
    pub fn gate(&self, number: u64, is_running: bool) -> Gate {
        let no = |reason: &str| Gate {
            can_merge: false,
            reason: reason.to_owned(),
        };
        let Some(status) = self.status(number) else {
            return no("Loading PR status…");
        };
        // The files of the session's branch change as it is merged.
        if is_running && self.is_own(number) {
            return no(WAITS);
        }
        status.gate()
    }
}

/// What shows of the pull requests in the row under the composer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    /// The one that is picked, before the branches, and all that are open.
    pub chip: Option<Chip>,
    pub rows: Vec<PullRow>,
    /// It isn't known yet if the branch has one.
    pub is_checking: bool,
    /// What can be done with the one that shows.
    pub cluster: Option<Cluster>,
    /// The branch's own, once it was merged.
    pub merged: Option<Merged>,
    /// The branch's own, once it was closed, if there is no other.
    pub closed: Option<u64>,
    /// One can be made for the branch.
    pub making: Option<Making>,
    /// Who would review what the branch changes, if there is something.
    pub reviewer: Option<String>,
}

/// What making a pull request for a session does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Making {
    pub button: Button,
    pub head: String,
    pub base: String,
    /// The branch is made first.
    pub is_new: bool,
    /// The user can write it, or make a draft. That needs a repository.
    pub has_more: bool,
    /// What happens, for the user to agree to.
    pub says: String,
    /// What of that happens to the folder, if something does.
    pub commits: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub number: u64,
    pub standing: Standing,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRow {
    pub number: u64,
    pub name: String,
    pub is_draft: bool,
    pub standing: Standing,
    pub is_shown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    pub number: u64,
    /// `None` for one without checks.
    pub tally: Option<Tally>,
    pub button: Button,
    /// The agent is to resolve its conflicts before it is merged.
    pub resolves: bool,
}

/// A button of the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub says: String,
    pub hint: String,
    pub is_busy: bool,
    pub can_press: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub number: u64,
    /// In a worktree, for what comes next.
    pub starts: Option<Button>,
}

/// What the user is asked before a pull request is merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    pub title: String,
    pub name: String,
    pub head: String,
    pub base: String,
    pub says: String,
    pub agrees: &'static str,
}

/// What happens where there is no remote.
const PRIVATE: &str = " It also makes a private repository on your GitHub account.";
const WITHOUT: &str =
    " Without a remote, it also makes a private repository on your GitHub account.";

impl Making {
    /// `None` when there is nothing to make one of, or it is there already.
    fn of(strip: &Strip, session: &Session, is_running: bool) -> Option<Self> {
        let (git, pulls) = (&strip.git, &strip.pulls);
        if git.is_detached {
            return None;
        }
        let own = pulls.own.as_ref().and_then(Option::as_ref);
        if own.is_some_and(|own| own.state != State::Closed) {
            return None;
        }
        let Some(Place::Own { branch, base }) = place(session, git) else {
            return None;
        };
        let is_new = git.own_branch().is_none();
        let has_lines = strip.counts().is_some();
        let has_work = match (is_new, git.has_commits) {
            // What is committed on the base is no difference to it.
            (true, true) => git.is_dirty,
            (true, false) => true,
            (false, _) => has_lines || strip.is_worktree && git.is_dirty,
        };
        if !has_work && pulls.doing != Some(Doing::Making) {
            return None;
        }
        let is_busy = pulls.doing == Some(Doing::Making);
        let is_idle = pulls.doing.is_none() && strip.doing.is_none();
        // Without a remote the service would make the base's history anew.
        let is_lost = is_new && git.has_commits && !git.has_remote;
        let hint = if is_lost {
            "This repository has no remote. Add the one on GitHub as origin first."
        } else if is_running {
            WAITS
        } else {
            ""
        };
        let head = branch.name;
        let first = if !git.is_repository {
            format!(
                "This folder has no git repository yet. Fleetify makes one: main with a first \
                 commit, and {head} with the session's work.{PRIVATE}"
            )
        } else if !git.has_commits {
            format!(
                "This repository has no commit yet. Fleetify makes main with a first one, and \
                 {head} with the session's work.{WITHOUT}"
            )
        } else if is_new {
            "Commits everything in the folder on a new branch.".to_owned()
        } else if git.is_dirty {
            "Commits everything in the folder that isn't yet.".to_owned()
        } else {
            String::new()
        };
        let first = if git.has_commits && !git.has_remote {
            format!("{first}{PRIVATE} All branches go there.")
        } else {
            first
        };
        let says = format!(
            "{first} Pushes the branch and opens the PR on GitHub; the title and description are \
             written for you."
        );
        Some(Self {
            button: Button {
                says: if is_busy { "Creating…" } else { "Create PR" }.to_owned(),
                hint: hint.to_owned(),
                is_busy,
                can_press: is_idle && !is_running && !is_lost,
            },
            head,
            base: base.name,
            is_new,
            has_more: git.has_commits,
            says: says.trim_start().to_owned(),
            commits: Some(first.trim().to_owned()).filter(|first| !first.is_empty()),
        })
    }

    /// What it is called unless the user says: what the session is, else its
    /// branch, in words.
    pub fn title(&self, session: &Session) -> String {
        const LONGEST: usize = 72;
        let title = session.title.trim();
        let title = Some(title).filter(|title| !title.is_empty() && *title != "New chat");
        let title = title.map_or_else(|| in_words(&self.head), str::to_owned);
        title.chars().take(LONGEST).collect()
    }
}

/// `fix/outbox-order` as "Outbox Order".
fn in_words(branch: &str) -> String {
    let name = branch.split_once('/').map_or(branch, |(_, name)| name);
    let words = name.split(['-', '_']).filter(|word| !word.is_empty());
    let words: Vec<_> = words
        .map(|word| {
            let mut letters = word.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            first.chain(letters).collect::<String>()
        })
        .collect();
    words.join(" ")
}

impl Look {
    pub fn of(strip: &Strip, session: &Session, is_running: bool) -> Self {
        let pulls = &strip.pulls;
        if !pulls.is_connected {
            return Self::default();
        }
        let is_idle = pulls.doing.is_none() && strip.doing.is_none();
        let shown = pulls.shown(strip.is_worktree);
        let rows = pulls.open.iter().filter(|_| !strip.is_worktree);
        let rows: Vec<_> = rows
            .map(|pull| PullRow {
                number: pull.number,
                name: pull.title.clone().unwrap_or_else(|| pull.head.clone()),
                is_draft: pull.is_draft,
                standing: pulls.standing(pull),
                is_shown: Some(pull.number) == shown,
            })
            .collect();
        let chip = rows.iter().find(|row| row.is_shown).map(|row| Chip {
            number: row.number,
            standing: row.standing,
            hint: format!(
                "#{} · {} — {} open {}, click to switch",
                row.number,
                row.standing.word(),
                rows.len(),
                if rows.len() == 1 { "PR" } else { "PRs" }
            ),
        });
        let is_checking = strip.git.own_branch().is_some() && pulls.own.is_none();
        let own = pulls.of_branch();
        let own_is = |state| own.filter(|own| own.state == state).map(|own| own.number);
        let merged = own_is(State::Merged).map(|number| Merged {
            number,
            starts: strip.is_worktree.then(|| {
                let is_busy = pulls.doing == Some(Doing::Starting);
                Button {
                    says: if is_busy {
                        "Starting…"
                    } else {
                        "Start next round"
                    }
                    .to_owned(),
                    hint: if is_running {
                        WAITS.to_owned()
                    } else {
                        "Carve a fresh worktree for the next round".to_owned()
                    },
                    is_busy,
                    can_press: is_idle && !is_running,
                }
            }),
        });
        let making = Making::of(strip, session, is_running).filter(|_| !is_checking);
        // Somebody else's isn't in the way of making the branch's own.
        let is_meant = |number: &u64| {
            making.is_none() || pulls.is_own(*number) || pulls.picked == Some(*number)
        };
        Self {
            closed: own_is(State::Closed).filter(|_| shown.is_none()),
            cluster: shown
                .filter(|number| !is_checking && is_meant(number))
                .map(|number| Cluster::of(pulls, number, is_idle, is_running)),
            chip,
            rows,
            is_checking,
            merged,
            reviewer: making
                .as_ref()
                .filter(|_| strip.git.has_commits)
                .map(|_| session.tool.clone()),
            making,
        }
    }

    /// The pull request that can be merged, or why none can.
    pub fn merges(&self) -> Result<u64, String> {
        let cluster = self.cluster.as_ref();
        let cluster = cluster.ok_or("There is no open pull request. Create one first.")?;
        if cluster.button.can_press {
            Ok(cluster.number)
        } else {
            Err(cluster.button.hint.clone())
        }
    }
}

impl Cluster {
    fn of(pulls: &Pulls, number: u64, is_idle: bool, is_running: bool) -> Self {
        let status = pulls.status(number);
        let tally = status.as_ref().map(Status::tally);
        let is_resolving = pulls.doing == Some(Doing::Resolving(number));
        let can_resolve = status.as_ref().is_some_and(Status::can_resolve);
        let resolves = is_resolving || can_resolve && pulls.is_own(number);
        let button = if resolves {
            let base = status.map(|status| status.base).unwrap_or_default();
            let hint = if is_running && !is_resolving {
                WAITS.to_owned()
            } else {
                format!(
                    "Have the session's agent resolve the conflicts with {base}, then squash + \
                     merge #{number}"
                )
            };
            Button {
                says: if is_resolving {
                    "Resolving…"
                } else {
                    "Resolve & merge"
                }
                .to_owned(),
                hint,
                is_busy: is_resolving,
                can_press: is_idle && !is_running,
            }
        } else {
            let gate = pulls.gate(number, is_running);
            let is_busy = pulls.doing == Some(Doing::Merging(number));
            Button {
                says: if is_busy { "Merging…" } else { "Merge" }.to_owned(),
                hint: gate.reason,
                is_busy,
                can_press: is_idle && gate.can_merge,
            }
        };
        Self {
            number,
            tally: tally.filter(|tally| tally.total() > 0),
            button,
            resolves,
        }
    }
}

impl Asking {
    /// What to ask before the pull request `number` is merged. `None` as long as
    /// little is known of it.
    pub fn of(strip: &Strip, number: u64) -> Option<Self> {
        let pulls = &strip.pulls;
        let Status {
            title, head, base, ..
        } = pulls.status(number)?;
        let is_own = pulls.is_own(number);
        let resolves = is_own && pulls.status(number)?.can_resolve();
        let first = if resolves {
            format!("The session's agent resolves the conflicts with {base} first. ")
        } else {
            String::new()
        };
        let after = if !is_own {
            "It isn't from this session's branch, and nothing changes in the folder.".to_owned()
        } else if strip.is_worktree {
            "The worktree stays until you start the next round.".to_owned()
        } else {
            format!(
                "The folder goes to {base}, and {head} is deleted on GitHub. On this computer \
                 the branch stays."
            )
        };
        Some(Self {
            title: format!("Merge #{number}?"),
            says: format!("{first}All its commits become one on {base}. {after}"),
            name: title,
            head,
            base,
            agrees: if resolves { "Resolve & merge" } else { "Merge" },
        })
    }
}

fn text(of: &Value, key: &str) -> Option<String> {
    let text = of[key].as_str().filter(|text| !text.is_empty());
    text.map(str::to_owned)
}
