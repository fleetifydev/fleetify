//! The models that Ollama has, and the ones it can pull.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use fleetify_desktop::ollama;
use fleetify_host::provider_changes;
use fleetify_viewmodel::settings::ollama as vm;
use fleetify_viewmodel::settings::providers::{bytes, ollama_standing, why, KeyWanted};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

use super::models::OllamaStage;
use super::ProviderStanding;
use crate::core::Core;
use crate::running::Running;

/// What an Ollama answered.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoundOllama {
    /// The address it was asked at.
    pub base_url: Option<String>,
    pub models: Vec<OllamaModel>,
    /// It refused, for want of a key or of another one.
    pub wants_key: bool,
}

/// A model that is there.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OllamaModel {
    pub name: String,
    pub size: Option<String>,
    /// Whether it is loaded.
    pub is_running: bool,
}

/// What Ollama's address thinks of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OllamaKey {
    Missing,
    Refused,
}

/// A model to pull, in one of its sizes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullableModel {
    pub name: String,
    pub about: String,
    /// What it can do, in a word each.
    pub can: Vec<String>,
    pub sizes: Vec<String>,
}

/// The pulls that run, and why others didn't work.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct OllamaPulls {
    pub running: Vec<OllamaPull>,
    pub errors: Vec<OllamaPullError>,
    /// How many times a model came or went: Ollama is to be asked again.
    pub changes: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct OllamaPull {
    /// The model that was asked for, with its size.
    pub target: String,
    pub percent: f64,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OllamaPullError {
    pub target: String,
    pub why: String,
}

impl From<vm::Found> for FoundOllama {
    fn from(found: vm::Found) -> Self {
        let models = found.models.into_iter().map(|model| OllamaModel {
            name: model.name,
            size: model.size.map(bytes),
            is_running: model.is_running,
        });
        Self {
            base_url: found.base_url,
            models: models.collect(),
            wants_key: found.wants_key,
        }
    }
}

impl From<vm::Pullable> for PullableModel {
    fn from(model: vm::Pullable) -> Self {
        Self {
            name: model.name,
            about: model.about,
            can: model.can.into_iter().map(str::to_owned).collect(),
            sizes: model.sizes,
        }
    }
}

/// The pulls, for whoever shows them.
#[derive(Default)]
struct Board {
    pulls: vm::Pulls,
    /// How many times each was pulled: only the last one's end counts.
    asked: HashMap<String, u32>,
    changes: u64,
}

impl Board {
    fn shown(&self) -> OllamaPulls {
        let running = self.pulls.running.iter();
        let errors = self.pulls.errors.iter();
        OllamaPulls {
            running: running
                .map(|(target, pull)| OllamaPull {
                    target: target.clone(),
                    percent: pull.percent,
                    status: pull.status.clone(),
                })
                .collect(),
            errors: errors
                .map(|(target, why)| OllamaPullError {
                    target: target.clone(),
                    why: why.clone(),
                })
                .collect(),
            changes: self.changes,
        }
    }
}

/// The board, and what tells of it. Nothing is told any more once it is closed.
struct Kept {
    board: Mutex<Board>,
    shown: watch::Sender<Option<OllamaPulls>>,
}

impl Kept {
    fn set<T>(&self, change: impl FnOnce(&mut Board) -> T) -> T {
        // Whole between any two calls, whoever panicked with it.
        let mut board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        let done = change(&mut board);
        let now = board.shown();
        self.shown.send_if_modified(|shown| match shown {
            Some(before) if *before != now => {
                *before = now;
                true
            }
            _ => false,
        });
        done
    }
}

/// Pulls models into Ollama and deletes them. It shows the pulls that were
/// started before it too.
#[derive(uniffi::Object)]
pub struct OllamaPuller {
    kept: Arc<Kept>,
    seen: tokio::sync::Mutex<watch::Receiver<Option<OllamaPulls>>>,
    core: fleetify_host::Link,
    _follows: Running,
}

#[uniffi::export]
impl OllamaPuller {
    /// The pulls once something of them is new, at first at once. Nothing once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> Option<OllamaPulls> {
        let mut seen = self.seen.lock().await;
        seen.changed().await.ok()?;
        let now = seen.borrow_and_update().clone();
        now
    }

    /// Ends the wait of whoever waits. The pulls go on.
    pub fn close(&self) {
        self.kept.shown.send_replace(None);
    }

    /// Pulls `target`, a model with or without its size, into the Ollama at
    /// `base`.
    pub fn pull(&self, target: String, base: Option<String>) {
        let nth = self.kept.set(|board| {
            board.pulls.start(&target).then(|| {
                let asked = board.asked.entry(target.clone()).or_default();
                *asked += 1;
                *asked
            })
        });
        let Some(nth) = nth else { return };
        let (services, kept) = (self.core.services(), self.kept.clone());
        self.core.handle().spawn(async move {
            // Answers when it is over.
            let answer = ollama::pull(&*services, target.clone(), base).await;
            kept.set(|board| {
                if board.asked.get(&target) != Some(&nth) {
                    return;
                }
                if answer["ok"] == true {
                    // What it said last may not have been heard.
                    board.pulls.end(&target);
                    board.changes += 1;
                } else {
                    let why = why(&answer, "Failed to start pull");
                    board.pulls.fail(&target, why);
                }
            });
        });
    }

    pub fn cancel(&self, target: String) {
        let kept = self.kept.clone();
        self.core.handle().spawn(async move {
            ollama::pull_cancel(target.clone()).await;
            kept.set(|board| board.pulls.end(&target));
        });
    }

    /// Deletes `target` from the Ollama at `base`.
    pub fn delete(&self, target: String, base: Option<String>) {
        // Why it didn't work the last time.
        self.kept.set(|board| board.pulls.errors.remove(&target));
        let (services, kept) = (self.core.services(), self.kept.clone());
        self.core.handle().spawn(async move {
            let answer = ollama::delete(&*services, target.clone(), base).await;
            kept.set(|board| {
                if answer["ok"] == true {
                    board.changes += 1;
                    return;
                }
                let why = if answer["code"] == "NOT_FOUND" {
                    "Already gone".to_owned()
                } else {
                    why(&answer, "Delete failed")
                };
                board.pulls.errors.insert(target, why);
            });
        });
    }
}

#[uniffi::export]
impl Core {
    /// Asks the Ollama at `base`, or at the address it is known to have, which
    /// models it has.
    pub async fn find_ollama(&self, base: Option<String>) -> Option<FoundOllama> {
        let services = self.link.services();
        let found = async move { provider_changes::find_ollama(&*services, base).await };
        self.done(found).await.ok().map(Into::into)
    }

    /// The models that are offered to pull before
    /// [`pullable_models`](Self::pullable_models) has answered.
    pub fn known_pullable_models(&self) -> Vec<PullableModel> {
        vm::listed().into_iter().map(Into::into).collect()
    }

    /// The models that are offered to pull. Nothing while the backend has no
    /// list of them.
    pub async fn pullable_models(&self) -> Option<Vec<PullableModel>> {
        let client = self.link.client().clone();
        let asked = self.done(async move { client.ollama_models().await });
        let models = asked.await.ok()?.ok()?;
        let models: Vec<_> = vm::suggested(models).into_iter().map(Into::into).collect();
        Some(models).filter(|models| !models.is_empty())
    }

    /// Pulls models, for as long as somebody shows them.
    pub fn ollama_puller(&self) -> OllamaPuller {
        let shown = watch::Sender::new(Some(OllamaPulls::default()));
        let mut seen = shown.subscribe();
        seen.mark_changed();
        let kept = Arc::new(Kept {
            board: Mutex::default(),
            shown,
        });
        let follows = {
            let (mut said, kept) = (self.pulls.subscribe(), kept.clone());
            self.link.handle().spawn(async move {
                loop {
                    let event: Value = match said.recv().await {
                        Ok(event) => event,
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => return,
                    };
                    kept.set(|board| {
                        if board.pulls.take(&event) {
                            board.changes += 1;
                        }
                    });
                }
            })
        };
        OllamaPuller {
            kept,
            seen: tokio::sync::Mutex::new(seen),
            core: self.link.clone(),
            _follows: follows.into(),
        }
    }
}

/// How Ollama stands, whose address may want a key.
#[uniffi::export]
pub fn standing_of_ollama(stage: OllamaStage, key: Option<OllamaKey>) -> ProviderStanding {
    let key = key.map(|key| match key {
        OllamaKey::Missing => KeyWanted::Missing,
        OllamaKey::Refused => KeyWanted::Refused,
    });
    ollama_standing(&stage.into(), key).into()
}

/// Whether `target`, a model with or without its size, is among `installed`.
#[uniffi::export]
pub fn has_ollama_model(target: &str, installed: Vec<String>) -> bool {
    vm::is_installed(target, &installed)
}
