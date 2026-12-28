//! The files that go with a message.

use std::path::PathBuf;

use fleetify_host::attachments::{packed, read};
use fleetify_viewmodel::chat::composer::{File, MOST_AT_ONCE, MOST_FILES};
use fleetify_viewmodel::chat::element::{about, Element, MOST_ELEMENTS};
use fleetify_viewmodel::chat::Outgoing;

use super::state::{ComposerFile, ComposerFileKind};
use super::{Came, Now};

/// A file that was added.
#[derive(Clone)]
pub(crate) struct Added {
    /// Its own, for as long as the composer is there.
    pub number: u64,
    pub what: What,
}

#[derive(Clone)]
pub(crate) enum What {
    File(File),
    /// An element of a web page that the message is about.
    Element(Box<Element>),
}

impl Added {
    pub fn file(&self) -> Option<&File> {
        match &self.what {
            What::File(file) => Some(file),
            What::Element(_) => None,
        }
    }

    pub fn element(&self) -> Option<&Element> {
        match &self.what {
            What::File(_) => None,
            What::Element(element) => Some(element),
        }
    }

    pub fn shown(&self) -> ComposerFile {
        let (name, about, is_code) = match &self.what {
            What::File(file) => (file.name.clone(), file.name.clone(), false),
            What::Element(element) => {
                (element.name(), element.about(), element.component.is_some())
            }
        };
        let kind = match &self.what {
            What::File(file) if file.content.preview.is_some() => ComposerFileKind::Image,
            What::File(_) => ComposerFileKind::File,
            What::Element(_) => ComposerFileKind::Element { is_code },
        };
        ComposerFile {
            number: self.number,
            name,
            about,
            kind,
        }
    }
}

/// The message that is made of `text` and what was added.
pub(super) fn outgoing(text: &str, added: &[Added]) -> Outgoing {
    let files = added.iter().filter_map(Added::file);
    Outgoing {
        text: about(added.iter().filter_map(Added::element), text),
        images: files.map(|file| file.content.clone()).collect(),
        ..Outgoing::default()
    }
}

/// Leaves as many as can go with one message, the first ones.
pub(super) fn keep_most(all: &mut Vec<Added>) {
    let (mut files, mut elements) = (0, 0);
    all.retain(|added| {
        let (count, most) = match added.what {
            What::File(_) => (&mut files, MOST_FILES),
            What::Element(_) => (&mut elements, MOST_ELEMENTS),
        };
        *count += 1;
        *count <= most
    });
}

impl Now {
    pub(super) fn added(&mut self, what: What) -> Added {
        self.files_seen += 1;
        Added {
            number: self.files_seen,
            what,
        }
    }

    pub(super) fn add_files(&mut self, files: Vec<File>) {
        for file in files {
            let added = self.added(What::File(file));
            self.files.push(added);
        }
        keep_most(&mut self.files);
    }

    /// The user picked an element of a web page, and wrote `words` about it.
    /// Nothing goes out: a page can say the same.
    pub(super) fn add_element(&mut self, element: Element, words: &str) {
        let added = self.added(What::Element(Box::new(element)));
        self.files.push(added);
        keep_most(&mut self.files);
        if !words.is_empty() {
            self.take_in(words);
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
        let ending = media_type.rsplit('/').next().unwrap_or("png");
        self.attach_named(format!("image.{ending}"), media_type, bytes);
    }

    pub(super) fn attach_named(&self, name: String, media_type: String, bytes: Vec<u8>) {
        let door = self.door.clone();
        self.links.runtime.spawn_blocking(move || {
            door.leave(Came::Files(vec![packed(name, Some(&media_type), bytes)]));
        });
    }
}
