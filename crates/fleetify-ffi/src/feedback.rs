//! What the user tells the people behind Fleetify (`feedback-modal.tsx`).

use std::path::PathBuf;

use fleetify_host::feedback::{self, Picture};
use fleetify_viewmodel::feedback::{About, MOST_PICTURES};

use crate::Core;

/// What it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FeedbackAbout {
    Love,
    Bug,
    Feature,
    Other,
}

impl From<About> for FeedbackAbout {
    fn from(about: About) -> Self {
        match about {
            About::Love => Self::Love,
            About::Bug => Self::Bug,
            About::Feature => Self::Feature,
            About::Other => Self::Other,
        }
    }
}

impl From<FeedbackAbout> for About {
    fn from(about: FeedbackAbout) -> Self {
        match about {
            FeedbackAbout::Love => Self::Love,
            FeedbackAbout::Bug => Self::Bug,
            FeedbackAbout::Feature => Self::Feature,
            FeedbackAbout::Other => Self::Other,
        }
    }
}

/// One of the things that it can be about.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FeedbackSubject {
    pub about: FeedbackAbout,
    pub name: String,
    /// What is asked while nothing is written.
    pub asks: String,
}

/// All of them, in the order they are listed.
#[uniffi::export]
pub fn feedback_subjects() -> Vec<FeedbackSubject> {
    let all = About::ALL.map(|about| FeedbackSubject {
        about: about.into(),
        name: about.name().to_owned(),
        asks: about.asks().to_owned(),
    });
    all.into()
}

/// How many pictures go with it at the most.
#[uniffi::export]
pub fn feedback_most_pictures() -> u32 {
    u32::try_from(MOST_PICTURES).unwrap_or(u32::MAX)
}

/// A picture that goes with it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FeedbackPicture {
    pub name: String,
    /// `image/png`.
    pub kind: String,
    pub data: Vec<u8>,
}

#[uniffi::export]
impl Core {
    /// Reads the file at `path`. Nothing where that is no picture, or too large.
    pub async fn feedback_picture(&self, path: String) -> Option<FeedbackPicture> {
        let read = async move { Picture::read(&PathBuf::from(path)).await };
        let picture = self.link.handle().spawn(read).await.ok()??;
        Some(FeedbackPicture {
            name: picture.name,
            kind: picture.kind.to_owned(),
            data: picture.bytes,
        })
    }

    /// Sends it. Returns what went wrong.
    pub async fn send_feedback(
        &self,
        about: FeedbackAbout,
        text: String,
        email: String,
        pictures: Vec<FeedbackPicture>,
    ) -> Option<String> {
        let send = async move {
            let pictures: Vec<_> = pictures
                .into_iter()
                .map(|picture| Picture {
                    name: picture.name,
                    kind: picture.kind,
                    bytes: picture.data,
                })
                .collect();
            feedback::send(about.into(), &text, &email, &pictures).await
        };
        let sent = self.link.handle().spawn(send).await;
        sent.unwrap_or_else(|error| Some(error.to_string()))
    }
}
