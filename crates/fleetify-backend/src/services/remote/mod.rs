//! Remote connections: saved servers (SSH for now) that sessions run on or
//! attach to. `model` holds the types and their validation; `store` keeps
//! them in SQLite; `ssh_cmd` builds the `ssh` command lines; `errors` turns
//! ssh's failures into messages for the user.

pub mod errors;
pub mod model;
pub mod ssh_cmd;
pub mod store;
