//! The branches under the composer, and the menus to change them.

use std::sync::Arc;

use fleetify_host::branches::{folder_of, SessionBranches};
use fleetify_viewmodel::chat::branches::{
    cut_in_the_middle, place, Branch, Doing, Place, Side, Strip, WAITS,
};

use super::state::{SyncButton, WorkBranch, WorkBranchMenu, WorkBranchRow, WorkCounts, WorkPlace};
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

    /// The app is in front again: the branches may be others.
    pub fn look_at_branches(&self) {
        self.now().with_branches(SessionBranches::look_again);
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
        let (chat, runtime) = (self.links.chat.clone(), self.links.runtime.clone());
        let branches = session.and_then(|session| SessionBranches::of(session, chat, runtime));
        self.branches = branches.map(Arc::new);
        self.door.other_branches.notify_one();
    }

    /// The branches the session works on.
    pub(super) fn place(&self) -> Option<WorkPlace> {
        let session = self.session().filter(|_| self.links.map.is_none())?;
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

fn menu(strip: &Strip, is_free: bool) -> Option<WorkBranchMenu> {
    let menu = strip.menu.as_ref()?;
    let rows = strip.rows().map(|rows| {
        let rows = rows.into_iter().map(|row| WorkBranchRow {
            is_base: strip.git.base.as_ref() == Some(&row.name),
            name: row.name,
            is_current: row.is_current,
            is_coming: row.is_coming,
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
