//! The Whisper models on this computer, and those on their way to it, as the
//! window shows them. They come on while the settings are closed.

use fleetify_host::voice::{Whisper, WhisperModels};
use gpui::{Context, Task};
use tokio::runtime::Handle;

pub struct VoiceModels {
    runtime: Handle,
    models: WhisperModels,
    /// How they were when they last changed.
    pub now: Whisper,
    _follows: Task<()>,
}

impl VoiceModels {
    pub fn new(runtime: Handle, cx: &mut Context<Self>) -> Self {
        let models = WhisperModels::new(runtime.clone());
        let mut changes = models.watch();
        let follows = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let now = changes.borrow_and_update().clone();
                let told = this.update(cx, |this, cx| {
                    this.now = now;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        Self {
            runtime,
            models,
            now: Whisper::default(),
            _follows: follows,
        }
    }

    /// Looks which are there.
    pub fn read(&self) {
        let models = self.models.clone();
        self.runtime.spawn(async move { models.read().await });
    }

    pub fn download(&self, id: &str) {
        self.models.download(id);
    }

    /// Stops a download. It is gone once it has stopped.
    pub fn cancel(&self, id: &str) {
        self.models.cancel(id);
    }
}
