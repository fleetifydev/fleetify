//! The files that go with a message.

use std::path::PathBuf;

use fleetify_host::attachments::{packed, read};
use fleetify_viewmodel::chat::composer::{File, MOST_AT_ONCE, MOST_FILES};
use fleetify_viewmodel::chat::Image;

use super::state::ComposerFile;
use super::{Came, Now};

/// A file that was added.
#[derive(Clone)]
pub(crate) struct Added {
    /// Its own, for as long as the composer is there.
    pub number: u64,
    pub file: File,
}

impl Added {
    pub fn shown(&self) -> ComposerFile {
        ComposerFile {
            number: self.number,
            name: self.file.name.clone(),
            is_image: self.file.content.preview.is_some(),
        }
    }

    /// What goes out of it with a message.
    pub fn content(&self) -> Image {
        self.file.content.clone()
    }
}

impl Now {
    pub(super) fn added(&mut self, file: File) -> Added {
        self.files_seen += 1;
        Added {
            number: self.files_seen,
            file,
        }
    }

    pub(super) fn add_files(&mut self, files: Vec<File>) {
        for file in files {
            if self.files.len() < MOST_FILES {
                let added = self.added(file);
                self.files.push(added);
            }
        }
    }

    pub(super) fn attach(&self, paths: Vec<String>) {
        let door = self.door.clone();
        self.links.runtime.spawn(async move {
            let mut files = Vec::new();
            for path in paths.into_iter().take(MOST_AT_ONCE).map(PathBuf::from) {
                match read(&path).await {
                    Ok(file) => files.push(file),
                    Err(error) => tracing::warn!(%error, "couldn't read a file to attach"),
                }
            }
            door.leave(Came::Files(files));
        });
    }

    pub(super) fn attach_image(&self, media_type: String, bytes: Vec<u8>) {
        let door = self.door.clone();
        self.links.runtime.spawn_blocking(move || {
            let ending = media_type.rsplit('/').next().unwrap_or("png");
            let name = format!("image.{ending}");
            door.leave(Came::Files(vec![packed(name, Some(&media_type), bytes)]));
        });
    }
}
