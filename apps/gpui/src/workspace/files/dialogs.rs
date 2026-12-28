//! The questions about a file or a folder (`workspace/panes/file-tree-actions.tsx`).

use std::future::Future;

use fleetify_host::session_files::SessionFiles;
use fleetify_viewmodel::workspace::files::{name_problem, stem};
use gpui::{Context, Window};

use super::FilesView;
use crate::overlays::tell;
use crate::ui::dialog::Question;

impl FilesView {
    pub(super) fn ask_to_create(
        &mut self,
        folder: &str,
        is_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = if is_folder { "New folder" } else { "New file" };
        let question = Question {
            title: title.into(),
            agree: "Create".into(),
            field: Some("".into()),
            check: Some(name_problem),
            ..Question::default()
        };
        let folder = folder.to_owned();
        self.ask(question, window, cx, move |files, name| async move {
            files.create(&folder, &name, is_folder).await
        });
    }

    pub(super) fn ask_to_rename(
        &mut self,
        path: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = Question {
            title: format!("Rename {name}").into(),
            agree: "Rename".into(),
            field: Some(name.to_owned().into()),
            selected: Some(stem(name)),
            check: Some(name_problem),
            ..Question::default()
        };
        let (path, before) = (path.to_owned(), name.to_owned());
        self.ask(question, window, cx, move |files, name| async move {
            if name == before {
                return Ok(());
            }
            files.rename(&path, &name).await
        });
    }

    pub(super) fn ask_to_delete(
        &mut self,
        path: &str,
        name: &str,
        is_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, message) = if is_folder {
            (
                format!("Delete the folder {name}?"),
                "Everything in it is deleted too. This can't be undone.",
            )
        } else {
            (format!("Delete {name}?"), "This can't be undone.")
        };
        let question = Question {
            title: title.into(),
            message: Some(message.into()),
            agree: "Delete".into(),
            is_destructive: true,
            ..Question::default()
        };
        let path = path.to_owned();
        self.ask(question, window, cx, move |files, _| async move {
            files.delete(&path).await
        });
    }

    /// Does what is asked about once the user agrees, and says so if that
    /// doesn't work.
    fn ask<F: Future<Output = Result<(), String>> + Send + 'static>(
        &mut self,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(SessionFiles, String) -> F + 'static,
    ) {
        let Some(files) = self.files.clone() else {
            return;
        };
        let (runtime, overlays) = {
            let state = self.state.read(cx);
            (state.runtime.clone(), state.overlays.clone())
        };
        let told = overlays.clone();
        overlays.update(cx, |overlays, cx| {
            let answer =
                move |name: gpui::SharedString, window: &mut Window, cx: &mut gpui::App| {
                    let done = runtime.spawn(act(files, name.trim().to_owned()));
                    window
                        .spawn(cx, async move |cx| {
                            if let Ok(Err(why)) = done.await {
                                tell(&told, "That didn't work", why, cx);
                            }
                        })
                        .detach();
                };
            overlays.ask(question, answer, window, cx);
        });
    }
}
