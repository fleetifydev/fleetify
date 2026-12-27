//! Sends what the user tells the people behind Fleetify, with their pictures.

use std::path::Path;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use fleetify_desktop::feedback::{send_feedback, AttachmentBody, FeedbackBody};
use fleetify_viewmodel::chat::composer::media_type;
use fleetify_viewmodel::feedback::{trouble, About, LARGEST_PICTURE};

/// A picture that goes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub name: String,
    /// `image/png`.
    pub kind: String,
    pub bytes: Vec<u8>,
}

impl Picture {
    /// Reads the file at `path`. Nothing where that is no picture, or too large.
    pub async fn read(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let kind = media_type(&name).filter(|kind| kind.starts_with("image/"))?;
        let about = tokio::fs::metadata(path).await.ok()?;
        if !about.is_file() || about.len() > LARGEST_PICTURE {
            return None;
        }
        let bytes = tokio::fs::read(path).await.ok()?;
        Some(Self {
            name,
            kind: kind.to_owned(),
            bytes,
        })
    }

    /// It as an address that has it in it.
    fn data_url(&self) -> String {
        let data = BASE64_STANDARD.encode(&self.bytes);
        format!("data:{};base64,{data}", self.kind)
    }
}

/// Sends `text` with the address to answer to, if one is given. Returns what
/// went wrong.
pub async fn send<'a>(
    about: About,
    text: &str,
    email: &str,
    pictures: impl IntoIterator<Item = &'a Picture>,
) -> Option<String> {
    let pictures = pictures.into_iter().map(|picture| AttachmentBody {
        name: Some(picture.name.clone()),
        data_url: Some(picture.data_url()),
    });
    let answer = send_feedback(FeedbackBody {
        comment: about.comment(text),
        email: Some(email.trim().to_owned()).filter(|email| !email.is_empty()),
        attachments: Some(pictures.collect()),
    });
    trouble(&answer.await)
}
