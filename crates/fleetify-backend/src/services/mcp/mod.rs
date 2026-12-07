//! MCP servers: the user's registry and its secrets, OAuth sign-in, the
//! status probe, and the server map each agent is spawned with.

pub mod auth;
pub mod bridge;
pub mod elicitation;
pub mod gateway;
pub mod github;
pub mod mcpb;
pub mod oauth_discovery;
pub mod options;
pub mod prober;
pub mod providers;
pub mod registry;
pub mod secrets;
pub mod spawn_config;
pub mod status;
