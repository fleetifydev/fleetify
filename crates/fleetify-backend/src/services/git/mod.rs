//! Git for sessions: cloning a remote into Fleetify's clones folder
//! ([`clone`]) and the per-session branches and worktrees ([`worktree`]).

pub mod clone;
#[cfg(any(test, feature = "test-util"))]
pub mod test_server;
pub mod worktree;
