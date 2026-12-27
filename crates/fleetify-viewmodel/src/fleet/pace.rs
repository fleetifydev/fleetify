//! How often what is on the map is read, and how long it says something.

use std::time::Duration;

/// Chats are read a few at a time.
pub const LOADING: usize = 3;
/// How long after a chat couldn't be read it is tried again.
pub const READ_AGAIN: Duration = Duration::from_secs(30);
/// Every so often, a few of a chat's changes become one of the map's.
pub const SETTLE: Duration = Duration::from_millis(100);
/// How often it is seen to what is due without a frame.
pub const LOOK_AROUND: Duration = Duration::from_millis(250);
/// How often the figures are read, and how soon after a turn started or ended.
pub const METRICS_EVERY: Duration = Duration::from_secs(15);
pub const METRICS_SOON: Duration = Duration::from_millis(1200);
/// How long after the return the map says what happened meanwhile, and for how
/// long.
pub const WELCOME_AFTER: Duration = Duration::from_millis(350);
pub const WELCOME_FOR: Duration = Duration::from_secs(6);
/// How long what the agents say of their accounts holds. Asking them starts
/// their programs.
pub const ACCOUNTS_HOLD: Duration = Duration::from_secs(15 * 60);
/// How long something that was said stands: it is no news again until then.
pub const SAID_FOR: Duration = Duration::from_millis(2600);
/// How long after an answer the next session that waits is gone to.
pub const AFTER_ANSWER: Duration = Duration::from_millis(1200);
/// How long the button of a message that was sent says so.
pub const SENT_FOR: Duration = Duration::from_millis(1500);
