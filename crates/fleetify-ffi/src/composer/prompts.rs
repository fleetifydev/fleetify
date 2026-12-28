//! The saved prompts that the user picks one from.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::SavedPrompt;
use fleetify_client::Client;
use fleetify_viewmodel::chat::saved_prompts::{badge, Prompts};
use tokio::runtime::Handle;

use super::Composer;

/// The prompts while they are open.
#[derive(uniffi::Object)]
pub struct PromptPicker {
    prompts: Mutex<Prompts>,
    client: Client,
    runtime: Handle,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PromptsLook {
    pub rows: Vec<PromptRow>,
    /// The place of the lit one.
    pub on: u32,
    /// What to say in place of the rows.
    pub says: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PromptRow {
    pub id: String,
    pub name: String,
    pub slug: String,
    /// Whose it is.
    pub badge: String,
    pub about: Option<String>,
}

impl PromptRow {
    fn of(prompt: &SavedPrompt) -> Self {
        let about = prompt.description.clone();
        Self {
            id: prompt.id.clone(),
            name: prompt.name.clone(),
            slug: prompt.slug.clone(),
            badge: badge(prompt),
            about: about.filter(|about| !about.is_empty()),
        }
    }
}

impl PromptPicker {
    fn prompts(&self) -> MutexGuard<'_, Prompts> {
        self.prompts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl PromptPicker {
    pub async fn read(&self) {
        let client = self.client.clone();
        let read = self
            .runtime
            .spawn(async move { client.saved_prompts().await });
        let read = match read.await {
            Ok(read) => read.map_err(|why| why.to_string()),
            Err(why) => Err(why.to_string()),
        };
        self.prompts().take(read);
    }

    pub fn look(&self) -> PromptsLook {
        let prompts = self.prompts();
        PromptsLook {
            rows: prompts.rows().map(PromptRow::of).collect(),
            on: prompts.on() as u32,
            says: prompts.says(),
        }
    }

    pub fn find(&self, typed: &str) {
        self.prompts().find(typed);
    }

    /// Lights the next row, or the one before.
    pub fn step(&self, down: bool) {
        self.prompts().step(down);
    }

    /// Lights the row at this place.
    pub fn light(&self, at: u32) {
        self.prompts().light(at as usize);
    }
}

#[uniffi::export]
impl Composer {
    /// The saved prompts, to be read.
    pub fn prompts(&self) -> Arc<PromptPicker> {
        Arc::new(PromptPicker {
            prompts: Mutex::default(),
            client: self.links.client.clone(),
            runtime: self.links.runtime.clone(),
        })
    }

    /// Sends the prompt that is lit. False when none is.
    pub fn send_prompt(&self, picker: &PromptPicker) -> bool {
        let picked = picker.prompts().picked().cloned();
        if let Some(prompt) = &picked {
            self.now().send_prompt(prompt);
        }
        picked.is_some()
    }
}
