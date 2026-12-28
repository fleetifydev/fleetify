//! The files and folders that the user picks for the library.

use std::future::Future;
use std::path::PathBuf;

use fleetify_host::library::Picked;
use gpui::{App, PathPromptOptions};
use tokio::runtime::Handle;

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
        let read = runtime
            .spawn(async move { Picked::read(&path).await })
            .await;
        read.unwrap_or_else(|error| Err(error.to_string()))
            .map(Some)
    }
}
