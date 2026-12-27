//! The files and folders that the user picks for the library.

use std::future::Future;
use std::path::PathBuf;

use fleetify_client::protocol::HandlerFile;
use gpui::{App, PathPromptOptions};
use tokio::runtime::Handle;

/// The largest file that is read: the backend takes little more in one call.
const LIMIT: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    File,
    Folder,
}

/// Has the system's own window ask for one. Nothing if the user picks none.
pub fn pick(what: What, cx: &App) -> impl Future<Output = Result<Option<PathBuf>, String>> {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: what == What::File,
        directories: what == What::Folder,
        multiple: false,
        prompt: None,
    });
    async move {
        match picked.await {
            Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Ok(None),
        }
    }
}

/// A file that was picked.
pub struct Picked {
    pub name: String,
    pub content: Vec<u8>,
}

impl Picked {
    /// What is written in it, as a browser reads it into a field.
    pub fn text(&self) -> String {
        let text = String::from_utf8_lossy(&self.content);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    pub fn into_handler(self) -> HandlerFile {
        use base64::Engine as _;
        HandlerFile {
            content_base64: base64::engine::general_purpose::STANDARD.encode(&self.content),
            name: self.name,
        }
    }
}

/// Has the user pick a file, and reads it.
pub fn pick_file(
    runtime: &Handle,
    cx: &App,
) -> impl Future<Output = Result<Option<Picked>, String>> {
    let picked = pick(What::File, cx);
    let runtime = runtime.clone();
    async move {
        let Some(path) = picked.await? else {
            return Ok(None);
        };
        let read = runtime.spawn(read(path)).await;
        read.unwrap_or_else(|error| Err(error.to_string()))
            .map(Some)
    }
}

async fn read(path: PathBuf) -> Result<Picked, String> {
    let about = tokio::fs::metadata(&path).await;
    let about = about.map_err(|error| error.to_string())?;
    if about.len() > LIMIT {
        return Err("The file is larger than 1 MB.".to_owned());
    }
    let content = tokio::fs::read(&path).await;
    let content = content.map_err(|error| error.to_string())?;
    let name = path.file_name().unwrap_or_default();
    Ok(Picked {
        name: name.to_string_lossy().into_owned(),
        content,
    })
}
