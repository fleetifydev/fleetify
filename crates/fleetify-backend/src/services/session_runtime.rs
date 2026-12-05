//! The session runtime as the backend hosts it: where its log lives, what
//! happens to a log file that can't be opened, what start-up does with the
//! turns the last run left in flight, and the driver that runs a session's
//! turns through the agent bridges.
//!
//! The runtime (`fleetify_session_runtime`) gives every session one actor
//! that owns its turn, its queue of sends and its prompts, so a turn belongs
//! to the app, not to the connection that started it.

/// Written into the transcript of a session whose turn was cut off because
/// the app closed while it ran.
pub const INTERRUPTED_NOTICE: &str =
    "Fleetify closed while this turn was running, so the turn stopped. Send a message to continue.";

/// What a window shows when a turn's task panicked.
pub const CRASHED_NOTICE: &str =
    "This turn stopped because of an internal error. Send a message to try again.";

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

mod boot;
mod driver;
mod log_store;
mod prompts;
mod stop;

pub use boot::reconcile_at_boot;
pub use driver::ChatTurnDriver;
pub use log_store::{open_log_store, runtime_db_path};
pub(crate) use prompts::{answers_of, permission_prompt, question_prompt, without_always};
pub use prompts::{permission_handler, question_asker, request_handler};
pub use stop::stop_session;
pub(crate) use stop::{stop_turn_then_session, stops_of};

#[cfg(test)]
mod tests;
