//! Reads what a session's folder has changed (`workspace/panes/diff-view.tsx`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::sessions::SessionListVm;
use fleetify_viewmodel::workspace::changes::{parse, project_of, ChangedFile, Place, Scope};
use tokio::runtime::Handle;
use tokio::sync::watch;

/// The files that the user marked as viewed, for as long as they are signed in.
#[derive(Clone, Default)]
pub struct Viewed(Arc<Mutex<HashSet<String>>>);

impl Viewed {
    fn all(&self) -> MutexGuard<'_, HashSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the file at `path`, all of it, is.
    pub fn has(&self, path: &str) -> bool {
        self.all().contains(path)
    }

    pub fn mark(&self, path: String, is_viewed: bool) {
        if is_viewed {
            self.all().insert(path);
        } else {
            self.all().remove(&path);
        }
    }

    pub fn clear(&self) {
        self.all().clear();
    }
}

/// The changes, as they were read last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Where the session works. Nothing is read without it.
    pub place: Option<Place>,
    pub project: String,
    pub files: Arc<Vec<ChangedFile>>,
    /// The diff itself.
    pub diff: Arc<str>,
    /// Another number means other changes. Files that were read whole before may
    /// be others then.
    pub version: usize,
    /// What is compared, where that is one of two: with the branch it came from,
    /// or what isn't committed.
    pub shows: Option<Scope>,
    pub base: Option<String>,
    pub branch: Option<String>,
    /// How many new files are left out of them.
    pub left_out: usize,
    pub is_loading: bool,
    /// Why they couldn't be read.
    pub trouble: Option<String>,
}

/// The changes of the folder that a session works in, for as long as they show.
/// Cheap to clone.
#[derive(Clone)]
pub struct SessionChanges {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    session: String,
    sessions: SessionListVm,
    now: watch::Sender<Arc<Changes>>,
    asked: Mutex<Asked>,
}

#[derive(Default)]
struct Asked {
    scope: Scope,
    /// How often they were asked for. An answer to an earlier one is too old.
    nth: usize,
}

impl SessionChanges {
    /// Reads them too.
    pub fn new(
        client: Client,
        runtime: Handle,
        sessions: SessionListVm,
        session: &str,
        scope: Scope,
    ) -> Self {
        let mut changed = sessions.sessions().subscribe();
        let kept = Arc::new(Kept {
            client,
            runtime,
            session: session.to_owned(),
            sessions,
            now: watch::Sender::default(),
            asked: Mutex::new(Asked { scope, nth: 0 }),
        });
        kept.settle();
        let own = Arc::downgrade(&kept);
        // A session can get a folder of its own once it has begun.
        kept.runtime.spawn(async move {
            while changed.next().await.is_some() {
                let Some(kept) = own.upgrade() else {
                    return;
                };
                kept.settle();
            }
        });
        Self { kept }
    }

    pub fn watch(&self) -> watch::Receiver<Arc<Changes>> {
        self.kept.now.subscribe()
    }

    /// Reads them again.
    pub fn read(&self, scope: Scope) {
        self.kept.asked().scope = scope;
        self.kept.read();
    }

    /// All of a file of the folder.
    pub async fn whole(&self, path: &str) -> Option<String> {
        let place = self.kept.now.borrow().place.clone()?;
        let file = place.file(path);
        let read = self.kept.client.read_file(&file, place.session.as_deref());
        let read = read.await;
        read.inspect_err(|error| tracing::debug!(%error, "a file couldn't be read"))
            .ok()
    }
}

impl Kept {
    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the changes of the folder that the session works in, if that is
    /// another than before.
    fn settle(self: &Arc<Self>) {
        let all = self.sessions.sessions().snapshot().0;
        let session = all.iter().find(|session| session.id == self.session);
        let place = session.and_then(|session| Place::of(session));
        let version = {
            let mut asked = self.asked();
            if self.now.borrow().place == place {
                return;
            }
            asked.nth += 1;
            asked.nth
        };
        let project = session.map_or("", |session| project_of(session));
        self.now.send_replace(Arc::new(Changes {
            place,
            project: project.to_owned(),
            version,
            ..Changes::default()
        }));
        self.read();
    }

    fn read(self: &Arc<Self>) {
        let Some(place) = self.now.borrow().place.clone() else {
            return;
        };
        let (scope, nth) = {
            let mut asked = self.asked();
            asked.nth += 1;
            (asked.scope, asked.nth)
        };
        self.change(|now| {
            now.is_loading = true;
            now.trouble = None;
        });
        let kept = self.clone();
        self.runtime.spawn(async move {
            let (client, folder) = (&kept.client, &place.folder);
            let session = place.session.as_deref();
            let (branch, diff) = tokio::join!(
                client.git_branch(folder, session),
                client.git_diff(folder, scope.asked(), session),
            );
            // A long one takes a while.
            let files = diff.as_ref().map(|diff| parse(&diff.diff));
            let asked = kept.asked();
            if asked.nth != nth {
                return;
            }
            kept.change(|now| {
                now.is_loading = false;
                if let Ok(branch) = branch {
                    now.branch = branch;
                }
                match (&diff, files) {
                    (Ok(diff), Ok(files)) => {
                        if *now.diff != *diff.diff {
                            now.files = Arc::new(files);
                            now.diff = (*diff.diff).into();
                            now.version = nth;
                        }
                        now.shows = match diff.scope.as_deref() {
                            Some("working") => Some(Scope::Working),
                            Some("branch") => Some(Scope::Branch),
                            _ => None,
                        };
                        now.base.clone_from(&diff.base_branch);
                        now.left_out = diff.untracked_left;
                    }
                    (Err(error), _) | (_, Err(error)) => now.trouble = Some(said(error)),
                }
            });
        });
    }

    fn change(&self, change: impl FnOnce(&mut Changes)) {
        self.now.send_modify(|now| change(Arc::make_mut(now)));
    }
}

fn said(error: &ClientError) -> String {
    match error {
        ClientError::Refused { message, .. } if message.trim().is_empty() => "Failed".to_owned(),
        ClientError::Refused { message, .. } => {
            // A server that can't be reached answers so.
            let said: Option<serde_json::Value> = serde_json::from_str(message).ok();
            let said = said.and_then(|said| said["error"].as_str().map(str::to_owned));
            said.unwrap_or_else(|| message.clone())
        }
        error => error.to_string(),
    }
}
