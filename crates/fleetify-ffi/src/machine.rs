//! What the app asks of the Mac it runs on.

use std::path::PathBuf;

use fleetify_desktop::{git, system};
use serde_json::Value;

use crate::core::Core;

/// An editor on this machine.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Editor {
    pub id: String,
    pub name: String,
}

/// An address that the app is to open.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LinkToOpen {
    /// As the system may have it.
    At { address: String },
    /// It leads to no page and to no mail. `why` is for the user.
    Refused { why: String },
}

/// Whether the system may open an address, whoever wrote it. Swift asks before each
/// one that it hands over.
#[uniffi::export]
pub fn link_to_open(address: &str) -> LinkToOpen {
    match system::link_to_open(address) {
        Ok(address) => LinkToOpen::At { address },
        Err(why) => LinkToOpen::Refused {
            why: why.to_owned(),
        },
    }
}

/// What git says of a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct FolderChanges {
    pub branch: Option<String>,
    /// Lines added and removed that aren't committed.
    pub plus: i64,
    pub minus: i64,
}

#[uniffi::export]
impl Core {
    /// The editors that a folder can be opened in.
    pub async fn editors(&self) -> Vec<Editor> {
        let found = self.link.handle().spawn(system::detect_editors());
        let found = found.await.unwrap_or_default();
        let editors = found["editors"].as_array().into_iter().flatten();
        editors
            .filter_map(|editor| {
                Some(Editor {
                    id: editor["id"].as_str()?.to_owned(),
                    name: editor["label"].as_str()?.to_owned(),
                })
            })
            .collect()
    }

    /// Opens a folder in one of the [`editors`](Self::editors).
    pub fn open_in_editor(&self, editor_id: String, folder: String) {
        self.link
            .handle()
            .spawn(async { tell(&system::open_in_editor(editor_id, folder).await) });
    }

    /// Opens a folder in Finder.
    pub fn open_folder(&self, folder: String) {
        self.link
            .handle()
            .spawn(async { tell(&system::open_path(folder).await) });
    }

    /// Shows a folder in Finder, in the one that it is in.
    pub fn show_folder(&self, folder: String) {
        self.link
            .handle()
            .spawn(async { tell(&system::show_item_in_folder(folder).await) });
    }

    /// Opens a page on the web, or a mail to write. Nothing else.
    pub fn open_link(&self, url: String) {
        self.link
            .handle()
            .spawn(async { tell(&system::open_external(url).await) });
    }

    /// What isn't committed in a folder, and the branch it is on.
    pub async fn changes_in(&self, folder: String) -> FolderChanges {
        let folder = PathBuf::from(folder);
        let asked = self
            .link
            .handle()
            .spawn(async move { git::working_diff(&folder).await });
        let answer = asked.await.unwrap_or_default();
        FolderChanges {
            branch: answer["branch"].as_str().map(str::to_owned),
            plus: answer["plus"].as_i64().unwrap_or(0),
            minus: answer["minus"].as_i64().unwrap_or(0),
        }
    }
}

/// Notes that the system didn't open something.
fn tell(answer: &Value) {
    if answer["ok"] != true {
        tracing::warn!(error = %answer["error"], "couldn't open what the user picked");
    }
}
