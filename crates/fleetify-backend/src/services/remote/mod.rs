//! Remote connections: saved servers (SSH for now) that sessions run on or
//! attach to. `model` holds the types and their validation; `store` keeps
//! them in SQLite; `ssh_cmd` builds the `ssh` command lines; `errors` turns
//! ssh's failures into messages for the user; `prompts` puts ssh's questions
//! to the user, `askpass` is the program ssh runs to ask them, `state`
//! holds the connection states and events the UI shows, and `manager` keeps
//! one live connection per server: each connection's `link` owns its ssh
//! processes, which `ssh_proc` runs, and `masters` stops the masters when
//! the app quits. `probe` finds out what a server has. `platform` says
//! which shell a server speaks: POSIX `sh`, or Windows PowerShell. `win`
//! holds the Windows side of every remote operation. `attachments` keeps
//! the servers a session running here has attached; `exec` runs commands
//! on a server and always stops them; `server_tools` are the tools an
//! agent gets for each attached server, `policy` decides what each
//! server's policy lets them do, and `context` tells the agent about them.
//! `profiles` says which agents may run on a server and how each signs in
//! there, and `run_target` writes which server and folder a session runs
//! in. `agent_run` starts an agent on a server and always stops it, and
//! `run` keeps each session's turn on a server and the agents it started;
//! `tunnel` is the end here of the forward those agents reach Fleetify
//! through. `workspace` is the Files and Git panels' view of a server
//! session's folder.
//! `ssh_config` reads the hosts in the user's `~/.ssh/config`. `summary`
//! is what an agent that starts other agents may know about the user's
//! servers. Tests run against the fake `ssh` in `testing`.

pub mod agent_run;
pub mod askpass;
pub mod attachments;
pub mod context;
pub mod errors;
pub mod exec;
mod link;
pub mod manager;
mod masters;
pub mod model;
pub mod platform;
pub mod policy;
pub mod probe;
pub mod profiles;
pub mod prompts;
pub mod run;
pub mod run_target;
pub mod server_tools;
pub mod ssh_cmd;
pub mod ssh_config;
mod ssh_proc;
pub mod state;
pub mod store;
pub mod summary;
#[cfg(all(test, unix))]
pub(crate) mod testing;
pub mod tunnel;
pub mod win;
pub mod workspace;

pub use manager::{CmdOutput, Lease, RemoteManager, RemoteManagerConfig};
pub use masters::shutdown_masters;
