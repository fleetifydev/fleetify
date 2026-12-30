//! What writes down speech: the models on this computer, Whisper's and
//! TinyASR's, and the
//! user's own keys (`settings/voice/voice-section.tsx`). There is one of
//! [`WhisperModels`] for the whole app: a download goes on when its page
//! closes. What an error says is for the user.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fleetify_desktop::events::EventSink;
use fleetify_desktop::voice;
use fleetify_viewmodel::settings::providers::why;
use fleetify_viewmodel::settings::voice::{Models, Progress, Provider};
use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::provider_changes::NOT_SAVED;

/// The models of Whisper and TinyASR, and those on their way to this computer.
#[derive(Debug, Clone, Default)]
pub struct Whisper {
    /// Nothing until they were looked for.
    pub models: Option<Models>,
    downloads: HashMap<String, Progress>,
    /// Why one didn't come, for as long as that is said, and which failure it
    /// was.
    failed: HashMap<String, (String, usize)>,
}

impl Whisper {
    /// How far the download of the model `id` is, if there is one.
    pub fn progress(&self, id: &str) -> Option<Progress> {
        self.downloads.get(id).copied()
    }

    /// Why the model `id` didn't come just now.
    pub fn error(&self, id: &str) -> Option<&str> {
        self.failed.get(id).map(|(why, _)| &**why)
    }
}

/// Cheap to clone.
#[derive(Clone)]
pub struct WhisperModels {
    kept: Arc<Kept>,
}

struct Kept {
    runtime: Handle,
    now: watch::Sender<Whisper>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// How often the models were looked for, and which of the looks shows.
    asked: usize,
    shown: usize,
    /// How many downloads failed.
    failures: usize,
    /// What stops each download.
    cancels: HashMap<String, Arc<AtomicBool>>,
}

/// Takes what one download says.
struct Said(watch::Sender<Progress>);

impl EventSink for Said {
    fn emit(&self, _: &str, payload: Value) {
        if let Some(progress) = Progress::from_event(&payload) {
            self.0.send_replace(progress);
        }
    }
}

/// Ends a while after `cancel` is set. A download looks at that only when more
/// of it comes, which over a connection that hangs may be never. What it leaves
/// behind goes with the next one.
async fn given_up(cancel: &AtomicBool) {
    const LOOKS: Duration = Duration::from_millis(200);
    const GRACE: Duration = Duration::from_secs(2);
    while !cancel.load(Ordering::Relaxed) {
        tokio::time::sleep(LOOKS).await;
    }
    tokio::time::sleep(GRACE).await;
}

impl WhisperModels {
    pub fn new(runtime: Handle) -> Self {
        Self {
            kept: Arc::new(Kept {
                runtime,
                now: watch::Sender::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Whisper> {
        self.kept.now.subscribe()
    }

    /// Looks which are there. The first time, that reads all of each. Returns
    /// once they are known.
    pub async fn read(&self) {
        let asked = {
            let mut state = self.state();
            state.asked += 1;
            state.asked
        };
        let listed = self.kept.runtime.spawn_blocking(voice::list_models);
        let models = Models::from_answer(listed.await.unwrap_or_default());
        let mut state = self.state();
        // One that was asked for later knows more.
        if models.is_none() || asked < state.shown {
            return;
        }
        state.shown = asked;
        self.kept.now.send_if_modified(|now| {
            let is_new = now.models != models;
            now.models = models;
            is_new
        });
    }

    /// Brings the model `id` to this computer, unless it is on its way.
    pub fn download(&self, id: &str) {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut state = self.state();
            if state.cancels.contains_key(id) {
                return;
            }
            state.cancels.insert(id.to_owned(), cancel.clone());
            self.kept.now.send_modify(|now| {
                now.failed.remove(id);
                now.downloads.insert(id.to_owned(), Progress::default());
            });
        }
        let (this, id) = (self.clone(), id.to_owned());
        self.kept.runtime.spawn(async move {
            let answer = this.fetch(&id, cancel).await;
            this.end(id, &answer).await;
        });
    }

    async fn fetch(&self, id: &str, cancel: Arc<AtomicBool>) -> Value {
        /// How often what shows is brought up to date.
        const PAUSE: Duration = Duration::from_millis(100);
        let (says, mut said) = watch::channel(Progress::default());
        let of = id.to_owned();
        let asked = self.kept.runtime.spawn(async move {
            let says = Said(says);
            tokio::select! {
                answer = voice::download_model(&says, cancel.clone(), of) => answer,
                () = given_up(&cancel) => json!({ "ok": false, "code": "CANCELLED" }),
            }
        });
        // Until the download is over, and what says how far it is with it.
        while said.changed().await.is_ok() {
            let progress = *said.borrow_and_update();
            self.kept.now.send_modify(|now| {
                now.downloads.insert(id.to_owned(), progress);
            });
            tokio::time::sleep(PAUSE).await;
        }
        asked.await.unwrap_or_default()
    }

    async fn end(&self, id: String, answer: &Value) {
        /// How long it is said that one didn't come.
        const SHOWS: Duration = Duration::from_secs(3);
        let has_come = answer["ok"] == true;
        let failure = {
            let mut state = self.state();
            state.cancels.remove(&id);
            if has_come {
                // A look that is under way may have been before it came.
                state.shown = state.asked + 1;
            }
            let has_failed = !has_come && answer["code"] != "CANCELLED";
            let failure = has_failed.then(|| {
                state.failures += 1;
                state.failures
            });
            self.kept.now.send_modify(|now| {
                now.downloads.remove(&id);
                if let (true, Some(models)) = (has_come, &mut now.models) {
                    models.arrived(&id);
                }
                if let Some(nth) = failure {
                    let why = why(answer, "Download failed");
                    now.failed.insert(id.clone(), (why, nth));
                }
            });
            failure
        };
        if has_come {
            return self.read().await;
        }
        let Some(failure) = failure else {
            return;
        };
        tokio::time::sleep(SHOWS).await;
        self.kept.now.send_if_modified(|now| {
            let is_said = now.failed.get(&id).is_some_and(|(_, nth)| *nth == failure);
            if is_said {
                now.failed.remove(&id);
            }
            is_said
        });
    }

    /// Stops a download. It is gone once it has stopped.
    pub fn cancel(&self, id: &str) {
        if let Some(cancel) = self.state().cancels.get(id) {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two uses, whoever panicked with it.
        let state = self.kept.state.lock();
        state.unwrap_or_else(PoisonError::into_inner)
    }
}

/// Enough of the saved key of `provider` to know it by. It asks the keychain,
/// so it doesn't belong on a window's thread.
pub fn key_preview(provider: Provider) -> Option<String> {
    voice::byok_preview(provider.id())
}

/// Saves `key` for `provider`, or deletes the saved one where it is empty.
/// Returns enough of what is saved then to know it by. It asks the keychain,
/// so it doesn't belong on a window's thread.
///
/// # Errors
///
/// When it couldn't be saved.
pub fn set_key(provider: Provider, key: &str) -> Result<Option<String>, String> {
    let answer = voice::set_byok_key(provider.id(), key);
    if answer["ok"] == true {
        Ok(key_preview(provider))
    } else {
        Err(why(&answer, NOT_SAVED))
    }
}
