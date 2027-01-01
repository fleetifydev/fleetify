//! What Settings → Voice shows: what writes down what is said, in which
//! language, the user's own keys for it, and the models of Whisper and TinyASR
//! on this computer. Keys go one way, to the keychain, and none is ever noted.

use fleetify_host::provider_changes::NOT_SAVED;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::voice::{self, Whisper, WhisperModels};
use fleetify_viewmodel::settings::voice as vm;
use fleetify_viewmodel::settings::voice::{Models, VoicePrefs, LANGUAGES};
use tokio::sync::{watch, Notify};

use crate::core::Core;

/// What writes down what is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceEngine {
    Auto,
    /// Fleetify's own server.
    Cloud,
    /// A provider, with the user's key.
    OwnKey,
    /// Whisper or TinyASR on this computer.
    Local,
}

impl From<vm::Engine> for VoiceEngine {
    fn from(engine: vm::Engine) -> Self {
        match engine {
            vm::Engine::Auto => Self::Auto,
            vm::Engine::Broker => Self::Cloud,
            vm::Engine::Byok => Self::OwnKey,
            vm::Engine::Local => Self::Local,
        }
    }
}

impl From<VoiceEngine> for vm::Engine {
    fn from(engine: VoiceEngine) -> Self {
        match engine {
            VoiceEngine::Auto => Self::Auto,
            VoiceEngine::Cloud => Self::Broker,
            VoiceEngine::OwnKey => Self::Byok,
            VoiceEngine::Local => Self::Local,
        }
    }
}

/// A provider that takes the user's own key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceProvider {
    Groq,
    OpenAi,
}

impl From<vm::Provider> for VoiceProvider {
    fn from(provider: vm::Provider) -> Self {
        match provider {
            vm::Provider::Groq => Self::Groq,
            vm::Provider::OpenAi => Self::OpenAi,
        }
    }
}

impl From<VoiceProvider> for vm::Provider {
    fn from(provider: VoiceProvider) -> Self {
        match provider {
            VoiceProvider::Groq => Self::Groq,
            VoiceProvider::OpenAi => Self::OpenAi,
        }
    }
}

/// What the user picked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VoiceSettings {
    pub engine: VoiceEngine,
    /// The code of the language.
    pub language: String,
    /// Of the engine. Empty where that has none to pick.
    pub model: String,
    /// Names and words to listen for.
    pub vocabulary: String,
    /// The provider whose key and models are shown.
    pub provider: VoiceProvider,
    /// Where what is said goes.
    pub note: String,
}

impl From<&VoicePrefs> for VoiceSettings {
    fn from(prefs: &VoicePrefs) -> Self {
        Self {
            engine: prefs.engine.into(),
            language: prefs.language.clone(),
            model: prefs.model.clone(),
            vocabulary: prefs.prompt.clone(),
            provider: prefs.provider().into(),
            note: prefs.note(),
        }
    }
}

/// What there is to pick from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VoiceChoices {
    pub engines: Vec<VoiceEngineChoice>,
    pub languages: Vec<VoiceLanguage>,
    pub providers: Vec<VoiceProviderChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VoiceEngineChoice {
    pub engine: VoiceEngine,
    pub name: String,
    pub about: String,
}

/// A language, by its own name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VoiceLanguage {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VoiceProviderChoice {
    pub provider: VoiceProvider,
    pub name: String,
    pub models: Vec<VoiceModelChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VoiceModelChoice {
    pub id: String,
    /// What it is good for.
    pub about: String,
}

/// What became of a key that was to be saved or deleted.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceKeyChange {
    /// Enough of what is saved now to know it by, if there is one.
    Done {
        preview: Option<String>,
    },
    Failed {
        why: String,
    },
}

/// The models for this computer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum WhisperState {
    /// This build can't run any.
    Unsupported,
    /// Those that know the language that was picked.
    Offered {
        models: Vec<WhisperModel>,
        /// What to know before one is picked.
        note: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WhisperModel {
    pub id: String,
    pub name: String,
    pub size: String,
    /// It is on this computer.
    pub is_here: bool,
    /// How far it is, while it is on its way.
    pub progress: Option<String>,
    /// Why it didn't come just now.
    pub error: Option<String>,
}

fn whisper_state(now: &Whisper, language: &str) -> Option<WhisperState> {
    let offered = now.models.as_ref()?;
    if *offered == Models::Unsupported {
        return Some(WhisperState::Unsupported);
    }
    let models = offered.knowing(language).map(|model| WhisperModel {
        id: model.id.clone(),
        name: model.name.clone(),
        size: format!("{} MB", model.size_mb),
        is_here: model.downloaded,
        progress: now.progress(&model.id).map(vm::Progress::text),
        error: now.error(&model.id).map(str::to_owned),
    });
    Some(WhisperState::Offered {
        models: models.collect(),
        note: offered.note(language).map(str::to_owned),
    })
}

/// The models for this computer. What was changed is in [`now`](Self::now) as
/// soon as the change returns.
#[derive(uniffi::Object)]
pub struct WhisperModelsUpdates {
    models: WhisperModels,
    /// The language that was picked is in it.
    remembered: UiStateStore,
    /// Held by whoever waits for the next one.
    changes: tokio::sync::Mutex<watch::Receiver<Whisper>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    pub fn voice_choices(&self) -> VoiceChoices {
        let engines = vm::Engine::ALL.map(|engine| VoiceEngineChoice {
            engine: engine.into(),
            name: engine.name().to_owned(),
            about: engine.about().to_owned(),
        });
        let languages = LANGUAGES.map(|(code, name)| VoiceLanguage {
            code: code.to_owned(),
            name: name.to_owned(),
        });
        let providers = vm::Provider::ALL.map(|provider| {
            let models = provider.models().iter();
            VoiceProviderChoice {
                provider: provider.into(),
                name: provider.name().to_owned(),
                models: models
                    .map(|(id, about)| VoiceModelChoice {
                        id: (*id).to_owned(),
                        about: (*about).to_owned(),
                    })
                    .collect(),
            }
        });
        VoiceChoices {
            engines: engines.into(),
            languages: languages.into(),
            providers: providers.into(),
        }
    }

    pub fn voice_settings(&self) -> VoiceSettings {
        (&self.remembered.get().voice).into()
    }

    /// Picks an engine, and a model that it has.
    pub fn pick_voice_engine(&self, engine: VoiceEngine) -> VoiceSettings {
        let whisper = self.whisper.watch();
        let whisper = whisper.borrow();
        let language = self.remembered.get().voice.language;
        let here = whisper.models.as_ref();
        let here = here.map(|models| models.downloaded(&language));
        let here = here.unwrap_or_default();
        self.change_voice(|prefs| prefs.switch_to(engine.into(), &here))
    }

    /// Picks a language, and the model for it where each has its own.
    pub fn pick_voice_language(&self, code: String) -> VoiceSettings {
        let whisper = self.whisper.watch();
        let whisper = whisper.borrow();
        self.change_voice(|prefs| prefs.pick_language(code, whisper.models.as_ref()))
    }

    /// Picks a provider, and its first model unless one of its own is picked.
    pub fn pick_voice_provider(&self, provider: VoiceProvider) -> VoiceSettings {
        self.change_voice(|prefs| prefs.pick_provider(provider.into()))
    }

    pub fn pick_voice_model(&self, id: String) -> VoiceSettings {
        self.change_voice(|prefs| prefs.model = id)
    }

    pub fn set_vocabulary(&self, words: String) -> VoiceSettings {
        self.change_voice(|prefs| prefs.prompt = words)
    }

    /// Enough of the saved key of `provider` to know it by.
    pub async fn voice_key_preview(&self, provider: VoiceProvider) -> Option<String> {
        let asked = move || voice::key_preview(provider.into());
        let asked = self.link.handle().spawn_blocking(asked);
        asked.await.ok().flatten()
    }

    /// Saves `key` for `provider`, or deletes the saved one where it is empty.
    pub async fn set_voice_key(&self, provider: VoiceProvider, key: String) -> VoiceKeyChange {
        let set = move || voice::set_key(provider.into(), &key);
        let set = self.link.handle().spawn_blocking(set).await;
        match set.unwrap_or_else(|_| Err(NOT_SAVED.to_owned())) {
            Ok(preview) => VoiceKeyChange::Done { preview },
            Err(why) => VoiceKeyChange::Failed { why },
        }
    }

    /// The models for this computer, which are looked for anew.
    pub fn whisper_models(&self) -> WhisperModelsUpdates {
        let models = self.whisper.clone();
        let updates = WhisperModelsUpdates {
            changes: tokio::sync::Mutex::new(models.watch()),
            models: models.clone(),
            remembered: self.remembered.clone(),
            closed: Notify::new(),
        };
        self.link.handle().spawn(async move { models.read().await });
        updates
    }

    /// Brings a model to this computer. That goes on when the page closes.
    pub fn download_whisper_model(&self, id: &str) {
        self.whisper.download(id);
    }

    /// Stops a download. It is gone once it has stopped.
    pub fn cancel_whisper_model(&self, id: &str) {
        self.whisper.cancel(id);
    }
}

impl Core {
    /// Changes what the user picked, and says how it is then.
    fn change_voice(&self, change: impl FnOnce(&mut VoicePrefs)) -> VoiceSettings {
        self.remembered.update(|state| change(&mut state.voice));
        self.voice_settings()
    }
}

#[uniffi::export]
impl WhisperModelsUpdates {
    /// Those for the language that is picked now. Nothing until they were
    /// looked for once.
    pub fn now(&self) -> Option<WhisperState> {
        let language = self.remembered.get().voice.language;
        whisper_state(&self.models.watch().borrow(), &language)
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits, or will.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}
