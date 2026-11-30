//! Remote connections: saved servers (SSH for now) that sessions run on or
//! attach to. `model` holds the types and their validation; `store` keeps
//! them in SQLite; `ssh_cmd` builds the `ssh` command lines.

pub mod model;
pub mod ssh_cmd;
pub mod store;
