//! Multiple accounts per provider/agent.
//!
//! A provider/agent can have several identities. Two flavors:
//!
//! * **CLI agent** (`claude`, `codex`, `kimi`, …): isolated by pointing the
//!   spawned subprocess at a private fake HOME via [`account_env`]. Each
//!   account's credentials live under
//!   `fleetify_home()/accounts/<provider_id>/<account_id>/`, written there by
//!   the agent's own login flow (run in a PTY with the same env override).
//! * **HTTP provider** (`openai`, `deepseek`, …): a labeled API key in the OS
//!   keychain (stored shell-side, keyed by the account `id`).
//!
//! The pre-existing, out-of-Fleetify login is surfaced as a synthetic
//! **System** account (id [`SYSTEM_ACCOUNT_ID`]) — the real HOME for CLI, the
//! legacy keychain key for HTTP. It is never a DB row, always listed first,
//! and can never be deleted. A `NULL` `session.account_id` resolves to it.

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

use crate::models::account::{Account, AccountCreate, AccountKind, AccountView, SYSTEM_ACCOUNT_ID};

mod config_dir;
mod env;
mod resolve;
mod store;

pub use config_dir::*;
pub use env::*;
pub use resolve::*;
pub use store::*;

/// Errors the accounts service can raise; the router maps these to HTTP codes.
#[derive(Debug)]
pub enum AccountError {
    /// Account is still referenced by a live session and `force` was not set.
    InUse(usize),
    /// No such account row.
    NotFound,
    /// The System account cannot be created, deleted, or renamed.
    SystemImmutable,
    Db(sqlx::Error),
    Io(std::io::Error),
}

impl From<sqlx::Error> for AccountError {
    fn from(e: sqlx::Error) -> Self {
        AccountError::Db(e)
    }
}

impl From<std::io::Error> for AccountError {
    fn from(e: std::io::Error) -> Self {
        AccountError::Io(e)
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccountError::InUse(n) => write!(f, "account is in use by {n} session(s)"),
            AccountError::NotFound => write!(f, "account not found"),
            AccountError::SystemImmutable => write!(f, "the System account cannot be modified"),
            AccountError::Db(e) => write!(f, "db error: {e}"),
            AccountError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

#[cfg(test)]
mod tests;
