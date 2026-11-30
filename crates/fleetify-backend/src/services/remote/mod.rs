//! Remote connections: saved servers (SSH for now) that sessions run on or
//! attach to. `model` holds the types and their validation; `store` keeps
//! them in SQLite; `ssh_cmd` builds the `ssh` command lines; `errors` turns
//! ssh's failures into messages for the user; `prompts` puts ssh's questions
//! to the user, `askpass` is the program ssh runs to ask them, `state`
//! holds the connection states and events the UI shows, and `manager` keeps
//! one live connection per server. Tests run against the fake `ssh` in
//! `testing`.

pub mod askpass;
pub mod errors;
pub mod manager;
pub mod model;
pub mod prompts;
pub mod ssh_cmd;
pub mod state;
pub mod store;
#[cfg(all(test, unix))]
pub(crate) mod testing;

pub use manager::{CmdOutput, Lease, RemoteManager, RemoteManagerConfig};
