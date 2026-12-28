//! What the user does with a session from its menu (`lib/session-actions.ts`,
//! `layout/use-session-delete.tsx`).

use std::future::Future;

use fleetify_client::protocol::Session;
use fleetify_host::chat_export::{self, Format};
use fleetify_host::session_removal::{self, is_terminal_linked, worktree_to_stash, Removal};
use fleetify_viewmodel::fleet::panel::{asks_to_archive, asks_to_stop};
use fleetify_viewmodel::sessions::CommandError;
use gpui::{App, Context, Entity, SharedString, Window};

use crate::overlays;
use crate::state::AppState;
use crate::ui::dialog::Question;

impl AppState {
    /// Waits for a command, only to note that it was refused.
    pub fn note<T: Send + 'static>(
        &self,
        what: &'static str,
        outcome: impl Future<Output = Result<T, CommandError>> + Send + 'static,
    ) {
        self.runtime.spawn(async move {
            if let Err(error) = outcome.await {
                tracing::warn!(%error, "couldn't {what} a session");
            }
        });
    }

    pub fn archive(&mut self, id: &str, cx: &mut Context<Self>) {
        self.note("archive", self.vm.archive(id));
        self.leave_session(id, cx);
    }

    pub fn pin(&self, id: &str, pinned: bool) {
        self.note("pin", self.vm.pin(id, pinned));
    }

    pub fn drop_on(&self, dragged: &str, target: &str) {
        self.note("move", self.vm.drop_on(dragged, target));
    }

    pub fn stop(&self, id: &str) {
        self.note("stop", self.vm.stop(id));
    }

    pub fn restart(&self, id: &str) {
        self.note("restart", self.vm.restart(id));
    }

    /// Makes a copy of the session, and opens it.
    pub fn fork(&self, id: &str, cx: &mut Context<Self>) {
        let copy = self.runtime.spawn(self.vm.fork(id));
        cx.spawn(async move |this, cx| match copy.await {
            Ok(Ok(copy)) => {
                let _ = this.update(cx, |this, cx| {
                    this.vm.add(copy.clone());
                    this.open_session(&copy.id, cx);
                });
            }
            Ok(Err(error)) => tracing::warn!(%error, "couldn't fork a session"),
            Err(error) => tracing::error!(%error, "a fork ended"),
        })
        .detach();
    }

    /// Archives every session in the list.
    pub fn archive_all(&mut self, cx: &mut Context<Self>) {
        for id in self.listed() {
            self.archive(&id, cx);
        }
    }

    /// The sessions in the list, folded away or not.
    fn listed(&self) -> Vec<String> {
        self.list()
            .places
            .iter()
            .map(|place| place.id.clone())
            .collect()
    }
}

fn ask(
    state: &Entity<AppState>,
    question: Question,
    answer: impl FnOnce(&Entity<AppState>, SharedString, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let overlays = state.read(cx).overlays.clone();
    let state = state.clone();
    overlays.update(cx, |overlays, cx| {
        let answer = move |typed, window: &mut Window, cx: &mut App| {
            answer(&state, typed, window, cx);
        };
        overlays.ask(question, answer, window, cx);
    });
}

/// Asks for the session's new name.
pub fn rename(state: &Entity<AppState>, session: &Session, window: &mut Window, cx: &mut App) {
    let question = Question {
        title: "Rename:".into(),
        agree: "OK".into(),
        field: Some(session.title.clone().into()),
        ..Question::default()
    };
    let id = session.id.clone();
    let answer =
        move |state: &Entity<AppState>, name: SharedString, _: &mut Window, cx: &mut App| {
            if !name.is_empty() {
                let state = state.read(cx);
                state.note("rename", state.vm.rename(&id, &name));
            }
        };
    ask(state, question, answer, window, cx);
}

/// Has the agent start over with its next message, once the user agrees.
pub fn reset(state: &Entity<AppState>, session: &Session, window: &mut Window, cx: &mut App) {
    let question = Question {
        title: format!("Reset \"{}\"?", session.title).into(),
        message: Some(
            "This wipes the Claude conversation cursor and starts the next message in a \
             brand-new Claude session. Your chat history here is preserved — only the upstream \
             resume id is dropped. Use this if the agent is stuck on \"No conversation found\"."
                .into(),
        ),
        agree: "OK".into(),
        ..Question::default()
    };
    let id = session.id.clone();
    let answer = move |state: &Entity<AppState>, _: SharedString, _: &mut Window, cx: &mut App| {
        let state = state.read(cx);
        state.note("reset", state.vm.reset(&id));
    };
    ask(state, question, answer, window, cx);
}

/// Stops these sessions once the user agrees.
pub fn stop_all(state: &Entity<AppState>, ids: Vec<String>, window: &mut Window, cx: &mut App) {
    if ids.is_empty() {
        return;
    }
    let question = Question {
        title: asks_to_stop(ids.len()).into(),
        agree: "OK".into(),
        ..Question::default()
    };
    let answer = move |state: &Entity<AppState>, _: SharedString, _: &mut Window, cx: &mut App| {
        let state = state.read(cx);
        for id in &ids {
            state.stop(id);
        }
    };
    ask(state, question, answer, window, cx);
}

/// Archives these sessions, which nobody touched for a day, once the user
/// agrees.
pub fn archive_idle(state: &Entity<AppState>, ids: Vec<String>, window: &mut Window, cx: &mut App) {
    if ids.is_empty() {
        return;
    }
    let question = Question {
        title: asks_to_archive(ids.len()).into(),
        agree: "OK".into(),
        ..Question::default()
    };
    let answer = move |state: &Entity<AppState>, _: SharedString, _: &mut Window, cx: &mut App| {
        state.update(cx, |state, cx| {
            for id in &ids {
                state.archive(id, cx);
            }
        });
    };
    ask(state, question, answer, window, cx);
}

/// Asks where to, and saves all that was said there.
pub fn export(
    state: &Entity<AppState>,
    session: &Session,
    format: Format,
    window: &mut Window,
    cx: &mut App,
) {
    let (client, runtime, overlays) = {
        let state = state.read(cx);
        let (client, runtime) = (state.client.clone(), state.runtime.clone());
        (client, runtime, state.overlays.clone())
    };
    let (folder, name) = chat_export::suggested(session, format);
    let picked = cx.prompt_for_new_path(&folder, Some(&name));
    let session = session.clone();
    window
        .spawn(cx, async move |cx| {
            let why = match picked.await {
                Ok(Ok(Some(path))) => {
                    let saved =
                        async move { chat_export::save(&client, &session, format, &path).await };
                    let saved = runtime.spawn(saved).await;
                    saved.unwrap_or_else(|why| Err(why.to_string())).err()
                }
                // Closed without a pick.
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(why)) => Some(why.to_string()),
            };
            if let Some(why) = why {
                overlays::tell(&overlays, "Couldn't export the session", why, cx);
            }
        })
        .detach();
}

/// Deletes the session once the user agrees.
pub fn delete(state: &Entity<AppState>, session: &Session, window: &mut Window, cx: &mut App) {
    let has_worktree = session
        .worktree_path
        .as_deref()
        .is_some_and(|path| !path.is_empty());
    let message = if worktree_to_stash(session).is_some() {
        "This permanently removes the session, its messages and its worktree. Uncommitted \
         changes in the worktree are kept in a git stash first; ignored files and nested \
         repositories in it are not. If the stash can't be made, nothing is deleted. This can't \
         be undone."
    } else if has_worktree && is_terminal_linked(session) {
        "This permanently removes the session and its messages. Its worktree is kept: a \
         terminal may be using it. This can't be undone."
    } else {
        "This permanently removes the session and its messages. This can't be undone."
    };
    let question = Question {
        title: format!("Delete \"{}\"?", session.title).into(),
        message: Some(message.into()),
        agree: "Delete".into(),
        is_destructive: true,
        ..Question::default()
    };
    let session = session.clone();
    ask(
        state,
        question,
        move |state, _, window, cx| delete_now(state, session, window, cx),
        window,
        cx,
    );
}

fn delete_now(state: &Entity<AppState>, session: Session, window: &mut Window, cx: &mut App) {
    let id = session.id.clone();
    let (vm, runtime) = {
        let is_new = state.update(cx, |state, _| state.deleting.insert(id.clone()));
        if !is_new {
            return;
        }
        let state = state.read(cx);
        (state.vm.clone(), state.runtime.clone())
    };
    let removed = runtime.spawn(async move {
        let removal = session_removal::delete(&vm, &session).await;
        (session, removal)
    });
    let state = state.clone();
    window
        .spawn(cx, async move |cx| {
            let removed = removed.await;
            state.update(cx, |state, _| state.deleting.remove(&id));
            let Ok((session, removal)) = removed else {
                return;
            };
            let _ = cx.update(|window, cx| tell_removal(&state, &session, removal, window, cx));
        })
        .detach();
}

fn tell_removal(
    state: &Entity<AppState>,
    session: &Session,
    removal: Removal,
    window: &mut Window,
    cx: &mut App,
) {
    let name = &session.title;
    let (title, message) = match removal {
        Removal::Removed => {
            state.update(cx, |state, cx| state.leave_session(&session.id, cx));
            return;
        }
        Removal::Stashed { stash, message } => {
            state.update(cx, |state, cx| state.leave_session(&session.id, cx));
            let project = &session.project_path;
            (
                "Uncommitted work kept in a git stash".to_owned(),
                format!(
                    "What \"{name}\" left uncommitted is in a git stash in {project}. There, \
                     `git stash list` shows it as \"{message}\". Restore it with \
                     `git stash apply {stash}`."
                ),
            )
        }
        Removal::Kept { why } => {
            state.update(cx, |state, cx| state.open_session(&session.id, cx));
            // The React UI says it in the session's chat.
            (
                "Nothing was deleted".to_owned(),
                format!(
                    "\"{name}\" wasn't deleted: what it left uncommitted in its worktree \
                     couldn't be saved in a git stash ({why}). The session and its worktree \
                     are as they were."
                ),
            )
        }
    };
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.tell(title, message, window, cx));
}

/// Deletes every session in the list once the user agrees.
pub fn delete_all(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let count = state.read(cx).list().places.len();
    let question = Question {
        title: format!("Delete all {count} sessions?").into(),
        message: Some(
            "This permanently removes every session in the list and its messages. Worktrees \
             Fleetify made are removed too; what they left uncommitted is not saved. This can't \
             be undone."
                .into(),
        ),
        agree: "Delete all".into(),
        is_destructive: true,
        ..Question::default()
    };
    // Those the user was asked about, not those that came since.
    let listed = state.read(cx).listed();
    let answer = move |state: &Entity<AppState>, _: SharedString, _: &mut Window, cx: &mut App| {
        state.update(cx, |state, cx| {
            for id in &listed {
                state.note("delete", state.vm.delete(id));
                state.leave_session(id, cx);
            }
        });
    };
    ask(state, question, answer, window, cx);
}
