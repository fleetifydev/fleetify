//! Dictation into the composer (`hooks/use-voice-dictation.ts`): whether it can
//! run, what is said when it can't, and where what was heard goes.

use serde_json::Value;

use crate::settings::voice::{Engine, Models, VoicePrefs};

/// Whether what is said can be written down. Only the engine on this computer
/// can be known not to: it needs a model that knows the language, and `models`
/// is nothing until they were looked for.
pub fn is_ready(prefs: &VoicePrefs, models: Option<&Models>) -> bool {
    prefs.engine != Engine::Local
        || models.is_some_and(|models| !models.downloaded(&prefs.language).is_empty())
}

/// What the composer's button is while it has to do with dictation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Mic {
    /// A press starts to listen.
    Rests,
    /// A press ends it, and what was said is written down.
    Listens,
    /// What was said is being written down.
    Writes,
}

impl Mic {
    pub fn name(self) -> &'static str {
        match self {
            Self::Rests => "Dictate",
            Self::Listens => "Stop dictating",
            Self::Writes => "Transcribing",
        }
    }

    /// What it says of itself, or why the last dictation `failed`.
    pub fn title(self, failed: Option<&str>) -> &str {
        match (self, failed) {
            (Self::Listens, _) => "Stop and insert what you said",
            (Self::Writes, _) => "Transcribing…",
            (Self::Rests, Some(why)) => why,
            (Self::Rests, None) => "Dictate: click to start, again to insert",
        }
    }
}

/// Whether the microphone that was `picked` isn't among those `listed` any more:
/// the system's own is what is used in its place. None listed says nothing.
pub fn is_gone<'a>(picked: Option<&str>, listed: impl IntoIterator<Item = &'a str>) -> bool {
    let mut listed = listed.into_iter().peekable();
    let is_told = listed.peek().is_some();
    is_told && picked.is_some_and(|picked| listed.all(|one| one != picked))
}

/// What was heard, which may be nothing, or what to say of why it wasn't
/// written down.
pub fn heard(answer: &Value) -> Result<Option<&str>, String> {
    if answer["ok"] != true {
        return Err(why(answer, "Transcription failed."));
    }
    let text = answer["text"].as_str().unwrap_or_default().trim();
    Ok(Some(text).filter(|text| !text.is_empty()))
}

/// What to say when the microphone can't be opened.
pub const CANT_LISTEN: &str = "Could not access the microphone. Check your system audio settings.";

fn why(answer: &Value, otherwise: &str) -> String {
    let known = match answer["code"].as_str().unwrap_or_default() {
        "NO_ENGINE" => {
            "No voice engine available — sign in, add an API key, or download a local model in \
             Settings → Voice."
        }
        "BROKER_UNREACHABLE" => {
            "Couldn't reach Fleetify cloud voice. Add a Groq or OpenAI key, or download a local \
             model, in Settings → Voice."
        }
        "NO_TOKEN" => "Sign in to Fleetify to use cloud voice. Open Settings → Account.",
        "QUOTA_EXCEEDED" => {
            "Daily voice quota reached. Switch to your own key or a local model in Settings → \
             Voice."
        }
        "NO_KEY" => "No API key saved. Add a Groq or OpenAI key in Settings → Voice.",
        "NO_MODEL" => "No local model downloaded. Download one in Settings → Voice.",
        "LOCAL_UNAVAILABLE" => {
            "Local Whisper engine not available in this build. Use Fleetify cloud or your own key."
        }
        _ => answer["error"].as_str().unwrap_or(otherwise),
    };
    known.to_owned()
}

/// Puts what was heard into `text` where the caret is, and says where the caret
/// is after it.
pub fn put_in(text: &str, caret: usize, heard: &str) -> (String, usize) {
    let (before, after) = text.split_at(text.floor_char_boundary(caret));
    let is_apart = before.is_empty() || before.ends_with(char::is_whitespace);
    let apart = if is_apart { "" } else { " " };
    let upto = format!("{before}{apart}{heard}");
    let caret = upto.len();
    (upto + after, caret)
}
