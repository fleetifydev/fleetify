//! The models that can be pulled into Ollama, and how the pulls go
//! (`settings/models/ollama-model-browser.tsx`).

use std::collections::{BTreeMap, BTreeSet};

use fleetify_client::protocol::OllamaModel;
use serde_json::Value;

/// A model to pull, in one of its sizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pullable {
    pub name: String,
    pub about: String,
    /// What it can do: `vision`, `tools`, `thinking`, `embedding`.
    pub can: Vec<&'static str>,
    pub sizes: Vec<String>,
}

type Listed = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

/// What is offered while the backend's list isn't there.
const LISTED: &[Listed] = &[
    (
        "llama3.2",
        "Meta's compact general-purpose model",
        &["tools"],
        &["1b", "3b"],
    ),
    (
        "qwen3.5",
        "Alibaba's multimodal general-purpose model",
        &["vision", "tools", "thinking"],
        &["0.8b", "2b", "4b", "9b", "27b"],
    ),
    (
        "gemma4",
        "Google's multimodal reasoning model",
        &["vision", "tools", "thinking"],
        &["e2b", "e4b", "12b", "26b", "31b"],
    ),
    (
        "ministral-3",
        "Mistral's compact vision-language model family",
        &["vision", "tools"],
        &["3b", "8b", "14b"],
    ),
    (
        "qwen2.5-coder",
        "Compact Qwen models for coding",
        &["tools"],
        &["0.5b", "1.5b"],
    ),
    (
        "qwen3-coder",
        "Code-specialized Qwen with tool calling",
        &["tools"],
        &["30b"],
    ),
    (
        "gpt-oss",
        "OpenAI's open-weight reasoning model",
        &["tools", "thinking"],
        &["20b", "120b"],
    ),
    (
        "deepseek-r1",
        "Open reasoning model",
        &["thinking"],
        &["1.5b", "7b", "8b", "14b", "32b"],
    ),
    (
        "qwen3-vl",
        "Qwen model for understanding images and text",
        &["vision", "tools", "thinking"],
        &["2b", "4b", "8b"],
    ),
    (
        "nomic-embed-text",
        "Compact text embedding model",
        &["embedding"],
        &[],
    ),
    (
        "qwen3-embedding",
        "Text embeddings for retrieval",
        &["embedding"],
        &["0.6b", "4b", "8b"],
    ),
];

/// The models offered before the backend's list is there, and without it.
pub fn listed() -> Vec<Pullable> {
    let models = LISTED.iter().map(|&(name, about, can, sizes)| Pullable {
        name: name.to_owned(),
        about: about.to_owned(),
        can: can.to_vec(),
        sizes: sizes.iter().map(|size| (*size).to_owned()).collect(),
    });
    models.collect()
}

/// `models`, the backend's list, as it is offered.
pub fn suggested(mut models: Vec<OllamaModel>) -> Vec<Pullable> {
    let priority = |model: &OllamaModel| model.priority.unwrap_or_default();
    models.sort_by(|a, b| priority(b).total_cmp(&priority(a)));
    let models = models.into_iter().map(|model| {
        let modalities = model.modalities.unwrap_or_default();
        let has = |of: &[String], what: &str| of.iter().any(|one| one == what);
        let can = [
            ("vision", has(&modalities.input, "image")),
            ("tools", model.tool_call == Some(true)),
            ("thinking", model.reasoning == Some(true)),
            ("embedding", has(&modalities.output, "embedding")),
        ];
        Pullable {
            name: model.id,
            about: model.note.unwrap_or_default(),
            can: can
                .into_iter()
                .filter_map(|(what, does)| does.then_some(what))
                .collect(),
            sizes: model.tags.unwrap_or_default(),
        }
    });
    models.collect()
}

/// Whether `target`, a model with or without its size, is among `installed`.
/// One pulled without gets the size `latest`.
pub fn is_installed(target: &str, installed: &[String]) -> bool {
    installed.iter().any(|name| {
        name == target
            || (!target.contains(':') && name.strip_suffix(":latest").is_some_and(|n| n == target))
    })
}

/// How far a pull is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pull {
    pub percent: f64,
    pub status: String,
}

/// The pulls that run, and why others didn't work, by what was asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pulls {
    pub running: BTreeMap<String, Pull>,
    pub errors: BTreeMap<String, String>,
    /// Those that are over. They may still say how far they were.
    over: BTreeSet<String>,
}

impl Pulls {
    /// Shows `target` as being pulled, before it says anything itself. `false`
    /// when it already is.
    pub fn start(&mut self, target: &str) -> bool {
        if self.running.contains_key(target) {
            return false;
        }
        self.errors.remove(target);
        self.over.remove(target);
        let pull = Pull {
            percent: 0.0,
            status: "starting".to_owned(),
        };
        self.running.insert(target.to_owned(), pull);
        true
    }

    /// Notes that a pull is over: it was cancelled, or has ended.
    pub fn end(&mut self, target: &str) {
        self.running.remove(target);
        self.over.insert(target.to_owned());
    }

    pub fn fail(&mut self, target: &str, why: impl Into<String>) {
        self.end(target);
        self.errors.insert(target.to_owned(), why.into());
    }

    /// Takes what a pull says. `true` once its model is there.
    pub fn take(&mut self, event: &Value) -> bool {
        let Some(model) = event["model"].as_str().filter(|model| !model.is_empty()) else {
            return false;
        };
        if let Some(error) = event["error"].as_str().filter(|error| !error.is_empty()) {
            self.fail(model, error);
            return false;
        }
        let status = event["status"].as_str().unwrap_or_default();
        if status == "success" {
            self.end(model);
            self.errors.remove(model);
            return true;
        }
        if self.over.contains(model) {
            return false;
        }
        let part = || {
            let total = event["total"].as_f64().filter(|total| *total > 0.0)?;
            Some(event["completed"].as_f64()? / total * 100.0)
        };
        let percent = event["percent"].as_f64().or_else(part);
        let pull = self.running.entry(model.to_owned()).or_default();
        if let Some(percent) = percent {
            pull.percent = percent;
        }
        pull.status = if status.is_empty() { "pulling" } else { status }.to_owned();
        false
    }
}

/// What an Ollama answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The address it was asked at.
    pub base_url: Option<String>,
    pub models: Vec<Pulled>,
    /// It refused, for want of a key or of another one.
    pub wants_key: bool,
}

/// A model that is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pulled {
    pub name: String,
    /// In bytes.
    pub size: Option<u64>,
    /// Whether it is loaded.
    pub is_running: bool,
}

impl Found {
    /// Reads what it said its models are, and which of them are `loaded`.
    pub fn read(found: &Value, loaded: &Value) -> Self {
        fn models(answer: &Value) -> impl Iterator<Item = (&str, &Value)> {
            let models = answer["models"].as_array().into_iter().flatten();
            models.filter_map(|model| {
                let name = model["name"].as_str().filter(|name| !name.is_empty())?;
                Some((name, model))
            })
        }
        let running: BTreeSet<&str> = models(loaded).map(|(name, _)| name).collect();
        let models = models(found).map(|(name, model)| Pulled {
            name: name.to_owned(),
            size: model["size"].as_u64().filter(|size| *size > 0),
            is_running: running.contains(name),
        });
        Self {
            base_url: found["base_url"].as_str().map(str::to_owned),
            models: models.collect(),
            wants_key: found["code"] == "AUTH",
        }
    }
}
