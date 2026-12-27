//! What the menus of the row over the composer list.

use std::time::{SystemTime, UNIX_EPOCH};

use fleetify_viewmodel::draft::branches::matching;
use fleetify_viewmodel::draft::history;
use fleetify_viewmodel::draft::repository::{self, Repos};

use super::state::{
    BranchList, BranchRow, ConversationAccount, ConversationList, ConversationRow, Repository,
    RepositoryList,
};
use super::{folder, Now, SessionDraft};

#[uniffi::export]
impl SessionDraft {
    /// The user's repositories with `typed` in their name.
    pub fn repositories(&self, typed: String) -> RepositoryList {
        match &self.own.now().repos {
            Repos::Loading => RepositoryList::Loading,
            Repos::NotConnected => RepositoryList::NotConnected,
            Repos::Failed(why) => RepositoryList::Failed { why: why.clone() },
            Repos::Listed(all) => {
                let found = repository::matching(all, &typed).into_iter();
                RepositoryList::Listed {
                    repositories: found
                        .map(|repo| Repository {
                            name: repo.name.clone(),
                            about: repo.about.clone(),
                            url: repo.url.clone(),
                            is_private: repo.is_private,
                        })
                        .collect(),
                }
            }
        }
    }

    /// The branches with `typed` in their name.
    pub fn branches(&self, typed: String) -> BranchList {
        let now = self.own.now();
        if now.draft.repository().is_some() {
            now.branches_there(&typed)
        } else {
            now.branches_here(&typed)
        }
    }

    /// The conversations with `typed` in what they are about.
    pub fn conversations(&self, typed: String) -> ConversationList {
        self.own.now().conversations(&typed)
    }
}

impl Now {
    /// Those of the repository to clone.
    fn branches_there(&self, typed: &str) -> BranchList {
        let answer = self.there.as_ref().and_then(|there| there.answer.as_ref());
        let list = BranchList {
            is_clone: true,
            ..BranchList::default()
        };
        let there = match answer {
            None => {
                return BranchList {
                    is_loading: true,
                    ..list
                }
            }
            Some(Err(why)) => {
                return BranchList {
                    failed: Some(why.clone()),
                    ..list
                }
            }
            Some(Ok(there)) => there,
        };
        let usual = there.default_branch.as_deref();
        let repository = self.draft.repository();
        let own = repository.and_then(|own| own.branch.as_deref());
        let row = |name: &str| BranchRow {
            name: name.to_owned(),
            is_on: Some(name) == own.or(usual),
            is_usual: Some(name) == usual,
        };
        let found = matching(&there.branches, typed);
        BranchList {
            is_nothing: found.is_empty(),
            local: found.into_iter().map(row).collect(),
            ..list
        }
    }

    /// Those of the draft's folder.
    fn branches_here(&self, typed: &str) -> BranchList {
        let list = BranchList {
            is_loading: self.reads_here.is_on(),
            ..BranchList::default()
        };
        let Some(here) = &self.here else {
            return list;
        };
        let rows = |all: &[String], current: Option<&str>| -> Vec<_> {
            let row = |name: &str| BranchRow {
                name: name.to_owned(),
                is_on: Some(name) == current,
                is_usual: false,
            };
            matching(all, typed).into_iter().map(row).collect()
        };
        let local = rows(&here.local, here.current.as_deref());
        let remote = rows(&here.remote, None);
        BranchList {
            is_nothing: local.is_empty() && remote.is_empty(),
            local,
            remote,
            ..list
        }
    }

    fn conversations(&self, typed: &str) -> ConversationList {
        let is_loading = self.reads_kept.is_on();
        let own = self.draft.session().claude_session_id.as_deref();
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let time = time.map_or(0, |since| since.as_millis());
        let time = i64::try_from(time).unwrap_or(i64::MAX);
        let found = history::matching(&self.kept, self.account.as_ref(), typed);
        let says = if !found.is_empty() || is_loading {
            None
        } else if self.account.is_some() || !typed.is_empty() {
            Some("No conversations match this filter.")
        } else {
            Some("No previous Claude conversations found.")
        };
        let accounts = history::accounts(&self.kept).into_iter();
        ConversationList {
            is_loading,
            here_only: self.here_only,
            count: self.kept.len(),
            accounts: accounts
                .map(|(account, count)| ConversationAccount {
                    name: account.name().to_owned(),
                    tone: percent(account.tone()),
                    count,
                    is_on: self.account.as_ref() == Some(account),
                })
                .collect(),
            rows: found
                .into_iter()
                .map(|one| ConversationRow {
                    id: one.id.clone(),
                    summary: one.summary.clone(),
                    age: one.age(time),
                    account: one.account.name().to_owned(),
                    tone: percent(one.account.tone()),
                    folder: one.folder_name().and(one.folder.as_deref()).map(folder),
                    is_on: own == Some(&*one.id),
                })
                .collect(),
            says: says.map(str::to_owned),
        }
    }
}

/// A part of 1 in percent.
fn percent(part: f32) -> u8 {
    (part.clamp(0.0, 1.0) * 100.0).round() as u8
}
