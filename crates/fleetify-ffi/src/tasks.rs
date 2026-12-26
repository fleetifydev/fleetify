//! What goes on beside a chat.

use std::sync::Arc;

use fleetify_host::session_tasks::{SessionTasks, READS};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::steps::shorten_paths;
use fleetify_viewmodel::workspace::tasks::{nothing, plain, Task, Tasks, SHOWN};
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};

use crate::Core;

/// The tasks of a session. They are followed for as long as somebody has this.
#[derive(uniffi::Object)]
pub struct TaskList {
    tasks: SessionTasks,
    session: String,
    runtime: Handle,
    now: watch::Receiver<Arc<Tasks>>,
    /// Held by whoever waits for the next change.
    changes: tokio::sync::Mutex<watch::Receiver<Arc<Tasks>>>,
    closed: Notify,
}

/// What a command wrote.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskOutput {
    pub text: String,
    /// There was more of it before.
    pub is_cut: bool,
}

#[uniffi::export]
impl Core {
    pub fn task_list(&self, session_id: &str) -> Arc<TaskList> {
        let tasks = self.view_models.tasks.clone();
        let now = if session_id == draft::ID {
            // Nothing works in it yet.
            watch::Sender::default().subscribe()
        } else {
            tasks.watch(session_id)
        };
        Arc::new(TaskList {
            tasks,
            session: session_id.to_owned(),
            runtime: self.link.handle().clone(),
            changes: tokio::sync::Mutex::new(now.clone()),
            now,
            closed: Notify::new(),
        })
    }
}

#[uniffi::export]
impl TaskList {
    pub fn now(&self) -> Tasks {
        (**self.now.borrow()).clone()
    }

    /// Takes those that are done off the list.
    pub fn clear_finished(&self) {
        self.tasks.clear_finished(&self.session);
    }

    /// Stops the turn, and with it what its agent left running.
    pub fn stop(&self) {
        self.tasks.stop(&self.session);
    }

    /// The end of what a command wrote into `file`, or nothing once that is
    /// gone.
    pub async fn output(&self, file: String) -> Option<TaskOutput> {
        let tasks = self.tasks.clone();
        let read = self.runtime.spawn(async move { tasks.output(&file).await });
        let read = read.await.ok().flatten()?;
        Some(TaskOutput {
            text: read.text,
            is_cut: read.is_cut,
        })
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}

/// How a task stands, where its line says so.
#[uniffi::export]
pub fn task_word(task: &Task) -> Option<String> {
    task.word().map(str::to_owned)
}

/// How long a task has gone on at `now`, in Unix milliseconds, or went on.
#[uniffi::export]
pub fn task_time(task: &Task, now: i64) -> Option<String> {
    task.time(now)
}

/// Whether stopping the turn stops it.
#[uniffi::export]
pub fn task_can_stop(task: &Task) -> bool {
    task.can_stop()
}

/// What a task says of what it wrote, without what colours that.
#[uniffi::export]
pub fn task_said(task: &Task) -> String {
    task.said.as_deref().map(plain).unwrap_or_default()
}

/// Where a server works, as short as it can be.
#[uniffi::export]
pub fn task_folder(task: &Task) -> Option<String> {
    task.folder.as_deref().map(shorten_paths)
}

/// What stands in the place of a command's output that has nothing in it.
/// `is_read`: that is known already.
#[uniffi::export]
pub fn task_said_nothing(is_read: bool, is_running: bool) -> String {
    nothing(is_read, is_running).to_owned()
}

/// How many of those that are done show at first, and how many more each time.
#[uniffi::export]
pub fn tasks_shown() -> u32 {
    SHOWN as u32
}

/// How often a command's output is read again while it runs, in seconds.
#[uniffi::export]
pub fn task_output_pause() -> f64 {
    READS.as_secs_f64()
}
