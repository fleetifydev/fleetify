//! A session's conversation as a file (`lib/export-chat.ts`).

use std::path::Path;

use fleetify_host::chat_export::{self as host, Format};

use crate::settings::diagnostics::SavePlace;
use crate::Core;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ExportFormat {
    Markdown,
    Json,
}

impl From<ExportFormat> for Format {
    fn from(format: ExportFormat) -> Self {
        match format {
            ExportFormat::Markdown => Self::Markdown,
            ExportFormat::Json => Self::Json,
        }
    }
}

/// What was said in a session, or why it couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SessionCopy {
    pub text: Option<String>,
    pub why: Option<String>,
}

#[uniffi::export]
impl Core {
    /// Where a session's file goes unless the user picks another place. Nothing
    /// if the session is gone.
    pub fn export_place(&self, session_id: &str, format: ExportFormat) -> Option<SavePlace> {
        let session = self.sessions().find(session_id)?;
        Some(host::suggested(&session, format.into()).into())
    }

    /// All that was said in a session, as Markdown.
    pub async fn session_markdown(&self, session_id: &str) -> SessionCopy {
        let Some(session) = self.sessions().find(session_id) else {
            return SessionCopy {
                text: None,
                why: Some("The session is gone.".to_owned()),
            };
        };
        let client = self.link.client().clone();
        let read = async move { host::markdown(&client, &session).await };
        let read = self.link.handle().spawn(read).await;
        match read.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(text) => SessionCopy {
                text: Some(text),
                why: None,
            },
            Err(why) => SessionCopy {
                text: None,
                why: Some(why),
            },
        }
    }

    /// Saves all that was said in a session to a file at `path`. A text is why it
    /// couldn't.
    pub async fn export_session(
        &self,
        session_id: &str,
        format: ExportFormat,
        path: String,
    ) -> Option<String> {
        let Some(session) = self.sessions().find(session_id) else {
            return Some("The session is gone.".to_owned());
        };
        let client = self.link.client().clone();
        let saved = self.link.handle().spawn(async move {
            host::save(&client, &session, format.into(), Path::new(&path)).await
        });
        match saved.await {
            Ok(saved) => saved.err(),
            Err(error) => Some(error.to_string()),
        }
    }
}
