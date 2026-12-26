//! What Settings → Diagnostics does.

use std::path::PathBuf;

use fleetify_desktop::{diagnostics, system};

use crate::core::Core;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where something is saved to unless the user picks another place.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SavePlace {
    pub folder: String,
    pub name: String,
}

impl From<(PathBuf, String)> for SavePlace {
    fn from((folder, name): (PathBuf, String)) -> Self {
        Self {
            folder: folder.display().to_string(),
            name,
        }
    }
}

/// How something went that the user asked for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum Outcome {
    Done { says: String },
    Failed { why: String },
}

#[uniffi::export]
impl Core {
    pub fn logs_place(&self) -> SavePlace {
        diagnostics::suggested_zip().into()
    }

    /// Saves the logs to a zip at `path`, and shows it in Finder.
    pub async fn save_logs(&self, path: String) -> Outcome {
        let out = PathBuf::from(&path);
        let saved = self.link.handle().spawn_blocking(move || {
            diagnostics::save_zip(diagnostics::logs_to_save()?, &out, VERSION)
        });
        match saved.await {
            Ok(Ok(says)) => {
                self.link.handle().spawn(system::show_item_in_folder(path));
                Outcome::Done { says }
            }
            Ok(Err(why)) => Outcome::Failed { why },
            Err(why) => Outcome::Failed {
                why: why.to_string(),
            },
        }
    }

    /// Opens the folder that they are in. A text is why it couldn't.
    pub async fn open_logs(&self) -> Option<String> {
        let opened = self
            .link
            .handle()
            .spawn_blocking(diagnostics::open_logs_folder);
        let opened = opened.await.unwrap_or_default();
        (opened["ok"] != true).then(|| {
            let why = opened["error"].as_str().unwrap_or("Couldn't open folder.");
            why.to_owned()
        })
    }

    /// What this Mac and the app are, for the user to paste somewhere.
    /// `language` is the one that the app shows itself in.
    pub fn diagnostic_info(&self, language: String) -> String {
        diagnostics::info_to_copy(VERSION, Some(language))
    }
}
