//! The saved prompts that `/prompts` lists (`prompts-picker.tsx`).

use std::sync::Arc;

use fleetify_client::protocol::SavedPrompt;

/// What the user picks one from.
#[derive(Debug, Clone, Default)]
pub struct Prompts {
    read: Option<Result<Arc<[SavedPrompt]>, String>>,
    typed: String,
    /// The place of the lit row.
    on: usize,
}

impl Prompts {
    /// Takes what was read, or why it couldn't be.
    pub fn take(&mut self, read: Result<Vec<SavedPrompt>, String>) {
        self.read = Some(read.map(Into::into));
        self.on = 0;
    }

    /// Looks for `typed`, in the names and slugs.
    pub fn find(&mut self, typed: &str) {
        let typed = typed.trim().to_lowercase();
        if self.typed != typed {
            self.typed = typed;
            self.on = 0;
        }
    }

    /// Those that match what is typed.
    pub fn rows(&self) -> impl Iterator<Item = &SavedPrompt> {
        let all = match &self.read {
            Some(Ok(all)) => &all[..],
            _ => &[],
        };
        all.iter().filter(|prompt| {
            [&prompt.name, &prompt.slug]
                .into_iter()
                .any(|text| text.to_lowercase().contains(&self.typed))
        })
    }

    /// What to say where no row is.
    pub fn says(&self) -> Option<String> {
        let says = match &self.read {
            None => "Loading prompts…",
            Some(Err(why)) => return Some(format!("Couldn't load prompts: {why}")),
            Some(Ok(all)) if all.is_empty() => {
                "No prompts yet — create one in Library or install a plugin."
            }
            Some(Ok(_)) if self.rows().next().is_none() => "No prompts match your search.",
            Some(Ok(_)) => return None,
        };
        Some(says.to_owned())
    }

    pub fn on(&self) -> usize {
        self.on
    }

    /// Lights the next row, or the one before. It stops at the ends.
    pub fn step(&mut self, down: bool) {
        let next = if down {
            self.on + 1
        } else {
            self.on.saturating_sub(1)
        };
        self.light(next);
    }

    /// Lights the row at this place, if there is one.
    pub fn light(&mut self, at: usize) {
        if self.rows().nth(at).is_some() {
            self.on = at;
        }
    }

    pub fn picked(&self) -> Option<&SavedPrompt> {
        self.rows().nth(self.on)
    }
}

/// The badge of a prompt: whose it is.
pub fn badge(prompt: &SavedPrompt) -> String {
    match &*prompt.source {
        "user" => "YOU".to_owned(),
        plugin => plugin.to_uppercase(),
    }
}

/// The prompt that `/prompts <typed>` means.
pub fn named<'a>(all: &'a [SavedPrompt], typed: &str) -> Option<&'a SavedPrompt> {
    let wanted = typed.split_whitespace().next()?.to_lowercase();
    let is = |name: &str| name.to_lowercase() == wanted;
    all.iter()
        .find(|prompt| is(&prompt.slug))
        .or_else(|| all.iter().find(|prompt| is(&prompt.id)))
}

/// Why `/prompts <typed>` sent nothing.
pub fn not_named(typed: &str) -> String {
    format!("No prompt matches \"{typed}\"")
}

/// Why a prompt without words isn't sent.
pub fn is_empty(prompt: &SavedPrompt) -> Option<String> {
    let is_empty = prompt.body.trim().is_empty();
    is_empty.then(|| format!("\"{}\" is empty", prompt.name))
}
