//! Remote connections: saved servers (SSH for now) that sessions run on or
//! attach to. `model` holds the types and their validation; `store` keeps
//! them in SQLite; `ssh_cmd` builds the `ssh` command lines; `errors` turns
//! ssh's failures into messages for the user; `prompts` puts ssh's questions
//! to the user, `askpass` is the program ssh runs to ask them, and `state`
//! holds the connection states and events the UI shows.

pub mod askpass;
pub mod errors;
pub mod model;
pub mod prompts;
pub mod ssh_cmd;
pub mod state;
pub mod store;
