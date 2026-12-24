//! How speech becomes text (`settings/voice/voice-section.tsx`): which engine
//! writes it down, in which language, and the models on this computer.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What writes down what is said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Auto,
    /// Fleetify's own server.
    Broker,
    /// A provider, with the user's key.
    Byok,
    /// Whisper on this computer.
    Local,
}

impl Engine {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Broker, Self::Byok, Self::Local];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Broker => "Fleetify cloud",
            Self::Byok => "Your own key",
            Self::Local => "On-device",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Auto => "Cloud → key → on-device. Picks the best available.",
            Self::Broker => "Managed, zero setup. Daily quota.",
            Self::Byok => "Groq or OpenAI. You pay the provider.",
            Self::Local => "Offline, private, free. Downloads a Whisper model.",
        }
    }
}

/// A provider that takes the user's own key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Groq,
    OpenAi,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Groq, Self::OpenAi];

    /// What its key is kept under.
    pub fn id(self) -> &'static str {
        match self {
            Self::Groq => "groq",
            Self::OpenAi => "openai",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Groq => "Groq",
            Self::OpenAi => "OpenAI",
        }
    }

    /// Its models, the first of which is picked with it, and what each is
    /// good for.
    pub fn models(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Groq => &[("whisper-large-v3-turbo", "Fast · multilingual")],
            Self::OpenAi => &[
                ("gpt-4o-transcribe", "Best accuracy"),
                ("gpt-4o-mini-transcribe", "Faster · cheaper"),
            ],
        }
    }

    /// Whose model this is.
    pub fn of(model: &str) -> Self {
        if model.starts_with("gpt-") {
            Self::OpenAi
        } else {
            Self::Groq
        }
    }
}

/// The languages to pick from: as they are kept, and by their own names.
pub const LANGUAGES: [(&str, &str); 12] = [
    ("auto", "Auto-detect"),
    ("en", "English"),
    ("tr", "Türkçe"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("pt", "Português"),
    ("ru", "Русский"),
    ("ar", "العربية"),
    ("zh", "中文"),
    ("ja", "日本語"),
];

/// What the user picked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoicePrefs {
    pub engine: Engine,
    pub language: String,
    /// Of the engine that was picked. Empty where that has none to pick.
    pub model: String,
    /// Names and words to listen for.
    pub prompt: String,
}

impl Default for VoicePrefs {
    fn default() -> Self {
        Self {
            engine: Engine::default(),
            language: LANGUAGES[0].0.to_owned(),
            model: String::new(),
            prompt: String::new(),
        }
    }
}

impl VoicePrefs {
    /// Picks another engine, and a model it has. `downloaded` is the first one
    /// on this computer.
    pub fn switch_to(&mut self, engine: Engine, downloaded: Option<&str>) {
        /// The best of those that can be downloaded.
        const BEST: &str = "large-v3-turbo";
        self.engine = engine;
        match engine {
            Engine::Auto => {}
            Engine::Broker => self.model.clear(),
            Engine::Byok => {
                let is_known = ["gpt-", "whisper-"]
                    .iter()
                    .any(|maker| self.model.starts_with(maker));
                if !is_known {
                    self.pick_provider(Provider::Groq);
                }
            }
            Engine::Local => self.model = downloaded.unwrap_or(BEST).to_owned(),
        }
    }

    /// The provider whose key and models are shown.
    pub fn provider(&self) -> Provider {
        Provider::of(&self.model)
    }

    pub fn pick_provider(&mut self, provider: Provider) {
        self.model = provider.models()[0].0.to_owned();
    }

    /// Where what is said goes.
    pub fn note(&self) -> String {
        match self.engine {
            Engine::Auto => "Picks the best available engine at transcription time.".to_owned(),
            Engine::Broker => "Audio is sent to Fleetify's server, forwarded to the provider, \
                               and not stored."
                .to_owned(),
            Engine::Byok => format!(
                "Audio is sent directly to {} using your key.",
                self.provider().name()
            ),
            Engine::Local => "Audio stays on your device — nothing is uploaded.".to_owned(),
        }
    }
}

/// A Whisper model for this computer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub size_mb: u32,
    pub downloaded: bool,
}

/// What there is to run on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Models {
    /// This build can't run any.
    Unsupported,
    Offered(Vec<Model>),
}

impl Models {
    /// Nothing where the answer isn't one.
    pub fn from_answer(mut answer: Value) -> Option<Self> {
        if answer["supported"] == false {
            return Some(Self::Unsupported);
        }
        let models = serde_json::from_value(answer["models"].take()).ok()?;
        Some(Self::Offered(models))
    }

    /// The first one that is on this computer.
    pub fn downloaded(&self) -> Option<&str> {
        let Self::Offered(models) = self else {
            return None;
        };
        let first = models.iter().find(|model| model.downloaded);
        first.map(|model| model.id.as_str())
    }

    /// Notes that a model has come.
    pub fn arrived(&mut self, id: &str) {
        if let Self::Offered(models) = self {
            for model in models.iter_mut().filter(|model| model.id == id) {
                model.downloaded = true;
            }
        }
    }
}

/// How far a download is, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    /// Zero where nobody says.
    pub total: u64,
}

impl Progress {
    /// Nothing where the event doesn't say.
    pub fn from_event(event: &Value) -> Option<Self> {
        Some(Self {
            received: event["received"].as_u64()?,
            total: event["total"].as_u64()?,
        })
    }

    /// "12.4 MB / 141 MB (9%)"
    pub fn text(self) -> String {
        const MB: f64 = 1_048_576.0;
        if self == Self::default() {
            return "Starting…".to_owned();
        }
        let (received, total) = (self.received as f64, self.total as f64);
        if self.total == 0 {
            return format!("{:.1} MB (0%)", received / MB);
        }
        let share = (received / total * 100.0).round();
        format!("{:.1} MB / {:.0} MB ({share}%)", received / MB, total / MB)
    }
}
