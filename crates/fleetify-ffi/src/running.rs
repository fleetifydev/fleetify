//! Work that goes on for as long as somebody wants it.

use tokio::task::{AbortHandle, JoinHandle};

/// A task that ends when this is dropped.
pub(crate) struct Running(AbortHandle);

impl<T> From<JoinHandle<T>> for Running {
    fn from(task: JoinHandle<T>) -> Self {
        Self(task.abort_handle())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}
