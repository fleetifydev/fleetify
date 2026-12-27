//! The Whisper models on this computer, and those on their way to it. They come
//! on while the settings are closed.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fleetify_desktop::events::EventSink;
use fleetify_desktop::voice;
use fleetify_viewmodel::settings::voice::{Models, Progress};
use gpui::{Context, SharedString, Task};
use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::settings::providers::kit::why;

pub struct VoiceModels {
    runtime: Handle,
    /// Nothing until they were asked for.
    pub models: Option<Models>,
    downloads: HashMap<String, Download>,
    /// Why one didn't come, for as long as that is said.
    failed: HashMap<String, (SharedString, Task<()>)>,
    reading: Task<()>,
}

struct Download {
    progress: Progress,
    cancel: Arc<AtomicBool>,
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

impl VoiceModels {
    pub fn new(runtime: Handle) -> Self {
        Self {
            runtime,
            models: None,
            downloads: HashMap::new(),
            failed: HashMap::new(),
            reading: Task::ready(()),
        }
    }

    /// Looks which are there. The first time, that reads all of each.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let read = self.runtime.spawn_blocking(voice::list_models);
        self.reading = cx.spawn(async move |this, cx| {
            let models = Models::from_answer(read.await.unwrap_or_default());
            let _ = this.update(cx, |this, cx| {
                if models.is_some() {
                    this.models = models;
                    cx.notify();
                }
            });
        });
    }

    pub fn progress(&self, id: &str) -> Option<Progress> {
        self.downloads.get(id).map(|download| download.progress)
    }

    pub fn error(&self, id: &str) -> Option<SharedString> {
        self.failed.get(id).map(|(why, _)| why.clone())
    }

    pub fn download(&mut self, id: String, cx: &mut Context<Self>) {
        /// How often what shows is brought up to date.
        const PAUSE: Duration = Duration::from_millis(100);
        if self.downloads.contains_key(&id) {
            return;
        }
        self.failed.remove(&id);
        let cancel = Arc::new(AtomicBool::new(false));
        let download = Download {
            progress: Progress::default(),
            cancel: cancel.clone(),
        };
        self.downloads.insert(id.clone(), download);
        cx.notify();
        let (says, mut said) = watch::channel(Progress::default());
        let of = id.clone();
        let asked = self.runtime.spawn(async move {
            let says = Said(says);
            tokio::select! {
                answer = voice::download_model(&says, cancel.clone(), of) => answer,
                () = given_up(&cancel) => json!({ "ok": false, "code": "CANCELLED" }),
            }
        });
        cx.spawn(async move |this, cx| {
            // Until the download is over, and what says how far it is with it.
            while said.changed().await.is_ok() {
                let progress = *said.borrow_and_update();
                let told = this.update(cx, |this, cx| {
                    if let Some(download) = this.downloads.get_mut(&id) {
                        download.progress = progress;
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
                cx.background_executor().timer(PAUSE).await;
            }
            let answer = asked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| this.end(id, &answer, cx));
        })
        .detach();
    }

    fn end(&mut self, id: String, answer: &Value, cx: &mut Context<Self>) {
        /// How long it is said that one didn't come.
        const SHOWS: Duration = Duration::from_secs(3);
        self.downloads.remove(&id);
        if answer["ok"] == true {
            if let Some(models) = &mut self.models {
                models.arrived(&id);
            }
            // A read that is under way may have looked before it came.
            self.read(cx);
        } else if answer["code"] != "CANCELLED" {
            let of = id.clone();
            let forget = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SHOWS).await;
                let _ = this.update(cx, |this, cx| {
                    this.failed.remove(&of);
                    cx.notify();
                });
            });
            let why = why(answer, "Download failed");
            self.failed.insert(id, (why, forget));
        }
        cx.notify();
    }

    /// Stops a download. It is gone once it has stopped.
    pub fn cancel(&self, id: &str) {
        if let Some(download) = self.downloads.get(id) {
            download.cancel.store(true, Ordering::Relaxed);
        }
    }
}
