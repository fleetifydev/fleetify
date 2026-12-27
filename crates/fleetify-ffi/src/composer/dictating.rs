//! Dictation: the microphone listens, and what was said goes into the field.

use std::future::Future;
use std::time::{Duration, Instant};

use fleetify_desktop::voice::capture::{self, RecordingState, VoiceDevice};
use fleetify_desktop::voice::transcribe_bytes;
use fleetify_viewmodel::chat::composer::Does;
use fleetify_viewmodel::chat::dictation::{heard, is_gone, is_ready, put_in, Mic, CANT_LISTEN};
use fleetify_viewmodel::settings::voice::{Engine, VoicePrefs};
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::sync::oneshot::error::TryRecvError;

use super::state::{ComposerDictation, ComposerEffect, MicButton, Microphone};
use super::{Came, Composer, Now};

/// How long it says why it didn't work.
const SAYS_WHY: Duration = Duration::from_secs(8);

/// What goes when its stage goes, the microphone above all: one that opens for
/// nobody closes again.
#[derive(Default)]
enum Stage {
    #[default]
    Rests,
    /// The microphone is being opened.
    Opens(oneshot::Receiver<Result<RecordingState, String>>),
    Listens(RecordingState),
    /// What was said is being written down.
    Writes(oneshot::Receiver<Value>),
}

#[derive(Default)]
pub(super) struct Dictation {
    stage: Stage,
    /// The settings, as they were when this last looked at them.
    prefs: VoicePrefs,
    /// Why it didn't work, and until when to say so.
    failed: Option<(String, Instant)>,
    microphones: Vec<VoiceDevice>,
}

impl Dictation {
    /// The microphone takes the place of the button that sends while a dictation
    /// runs, and while there is nothing to send if `can_start`.
    fn mic(&self, can_start: bool) -> Option<Mic> {
        match self.stage {
            Stage::Listens(_) => Some(Mic::Listens),
            Stage::Writes(_) => Some(Mic::Writes),
            Stage::Rests | Stage::Opens(_) => can_start.then_some(Mic::Rests),
        }
    }

    /// Whether what was said, or is being said, is still to come.
    pub fn is_dictating(&self) -> bool {
        !matches!(self.stage, Stage::Rests)
    }

    pub fn forget(&mut self, now: Instant) {
        if self.failed.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.failed = None;
        }
    }

    pub fn forget_why(&mut self) {
        self.failed = None;
    }

    /// Closes the microphone, whatever was said.
    pub fn stop_listening(&mut self) {
        if matches!(self.stage, Stage::Opens(_) | Stage::Listens(_)) {
            self.stage = Stage::Rests;
        }
    }
}

impl Composer {
    /// Has the composer looked at once more whenever another model is on this
    /// computer, or one is gone from it.
    pub(super) fn models_change(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut whisper = self.links.whisper.watch();
        let mut known = whisper.borrow_and_update().models.clone();
        let door = self.now().door.clone();
        async move {
            // One may have come before this looked.
            door.knock();
            while whisper.changed().await.is_ok() {
                // How far a download is says nothing here.
                let models = whisper.borrow_and_update().models.clone();
                if models != known {
                    known = models;
                    door.knock();
                }
            }
        }
    }
}

impl Now {
    /// What the window shows of it, with a button that `does` this.
    pub(super) fn dictation(&self, does: Does) -> ComposerDictation {
        let Dictation { prefs, failed, .. } = &self.dictation;
        let failed = failed.as_ref().map(|(why, _)| why);
        let can_start = does == Does::Listen && {
            let whisper = self.links.whisper.watch();
            let whisper = whisper.borrow();
            is_ready(prefs, whisper.models.as_ref())
        };
        let mic = self.dictation.mic(can_start).map(|mic| MicButton {
            does: mic,
            name: mic.name().to_owned(),
            title: mic.title(failed.map(|why| &**why)).to_owned(),
        });
        let microphones = self.dictation.microphones.iter().map(|one| Microphone {
            id: one.id.clone(),
            name: one.name.clone(),
            is_default: one.is_default,
        });
        ComposerDictation {
            mic,
            failed: failed.cloned(),
            microphones: microphones.collect(),
            microphone: prefs.microphone.clone(),
        }
    }

    /// Looks whether dictation could work. The settings may have changed, and a
    /// model may have been put on this computer or be gone from it.
    pub(super) fn look_at_voice(&mut self) {
        self.dictation.prefs = self.links.remembered.get().voice;
        if self.dictation.prefs.engine != Engine::Local {
            return;
        }
        let whisper = self.links.whisper.clone();
        self.links
            .runtime
            .spawn(async move { whisper.read().await });
    }

    /// The button was pressed: starts to listen, or writes down what was said.
    pub(super) fn dictate(&mut self) {
        self.dictation.prefs = self.links.remembered.get().voice;
        self.dictation.stage = match std::mem::take(&mut self.dictation.stage) {
            Stage::Rests => Stage::Opens(self.listen()),
            Stage::Listens(recording) => Stage::Writes(self.write_down(recording)),
            busy => busy,
        };
    }

    fn listen(&mut self) -> oneshot::Receiver<Result<RecordingState, String>> {
        self.dictation.failed = None;
        let microphone = self.dictation.prefs.microphone.clone();
        let runtime = self.links.runtime.clone();
        self.has_done(async move {
            // It waits for the system to open it.
            let opened = runtime.spawn_blocking(move || capture::start(microphone.as_deref()));
            opened
                .await
                .unwrap_or_else(|panicked| Err(panicked.to_string()))
        })
    }

    fn write_down(&self, recording: RecordingState) -> oneshot::Receiver<Value> {
        let prefs = self.dictation.prefs.clone();
        let ended = self
            .links
            .runtime
            .spawn_blocking(move || capture::stop_and_encode(recording));
        self.has_done(async move {
            let said = ended.await.unwrap_or_default();
            let engine = prefs.engine.id().to_owned();
            transcribe_bytes(said, engine, prefs.language, prefs.model, prefs.prompt).await
        })
    }

    /// Has `work` done, and the composer looked at once it is. Nothing comes of
    /// work that panicked.
    fn has_done<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tell, told) = oneshot::channel();
        let door = self.door.clone();
        let work = self.links.runtime.spawn(work);
        self.links.runtime.spawn(async move {
            match work.await {
                // Nobody may wait for it any more.
                Ok(done) => drop(tell.send(done)),
                Err(_) => drop(tell),
            }
            door.knock();
        });
        told
    }

    /// Goes on with a dictation once what it waits for is there.
    pub(super) fn look_at_dictation(&mut self) {
        match std::mem::take(&mut self.dictation.stage) {
            Stage::Opens(mut opened) => match opened.try_recv() {
                Ok(Ok(recording)) => self.dictation.stage = Stage::Listens(recording),
                Err(TryRecvError::Empty) => self.dictation.stage = Stage::Opens(opened),
                failed => {
                    if let Ok(Err(why)) = failed {
                        tracing::warn!(target: "voice", why, "the microphone didn't open");
                    }
                    self.say_why(CANT_LISTEN.to_owned());
                }
            },
            Stage::Writes(mut written) => match written.try_recv() {
                Err(TryRecvError::Empty) => self.dictation.stage = Stage::Writes(written),
                answer => match heard(&answer.unwrap_or_default()) {
                    Ok(Some(words)) => self.put_in_heard(words),
                    Ok(None) => {}
                    Err(why) => self.say_why(why),
                },
            },
            other => self.dictation.stage = other,
        }
    }

    pub(super) fn put_in_heard(&mut self, words: &str) {
        let (text, caret) = put_in(&self.text, self.caret, words);
        self.set_text_at(&text, caret);
        if !self.is_locked() {
            self.effects.push(ComposerEffect::Heard);
        }
    }

    /// Says for a while why it didn't work.
    fn say_why(&mut self, why: String) {
        self.dictation.failed = Some((why, Instant::now() + SAYS_WHY));
        self.door.knock_after(SAYS_WHY, &self.links.runtime);
    }

    /// The system doesn't let the app listen.
    pub(super) fn cant_listen(&mut self) {
        self.say_why(CANT_LISTEN.to_owned());
    }

    pub(super) fn look_for_microphones(&self) {
        let door = self.door.clone();
        let look = move || door.leave(Came::Microphones(capture::list_devices()));
        self.links.runtime.spawn_blocking(look);
    }

    pub(super) fn take_microphones(&mut self, listed: Vec<VoiceDevice>) {
        let picked = self.links.remembered.get().voice.microphone;
        if is_gone(picked.as_deref(), listed.iter().map(|one| &*one.id)) {
            self.pick_microphone(None);
        }
        self.dictation.microphones = listed;
    }

    /// Without one it is the system's own.
    pub(super) fn pick_microphone(&mut self, picked: Option<String>) {
        self.dictation.prefs.microphone.clone_from(&picked);
        self.links
            .remembered
            .update(|kept| kept.voice.microphone = picked);
    }
}
