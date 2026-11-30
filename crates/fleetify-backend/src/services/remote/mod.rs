//! Remote connections: saved servers (SSH for now) that sessions run on or
//! attach to. `model` holds the types and their validation; `store` keeps
//! them in SQLite.

pub mod model;
pub mod store;
