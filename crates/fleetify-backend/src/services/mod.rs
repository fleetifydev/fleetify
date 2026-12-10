//! Non-bridge services. Phase 2 lands worktree/clone + git/gh helpers.

pub mod activity_logger;
pub mod admission;
pub mod agent_messages;
pub mod agents;
pub mod brackets;
pub mod browser;
pub mod claude_history;
pub mod cli_sessions;
pub mod cloud_auth;
pub mod compactor;
pub mod dispatch_exec;
pub mod dispatch_prompts;
pub mod execution;
pub mod extensions;
pub mod features;
pub mod fleet_agent_mode;
pub mod fleet_rules;
pub mod fs;
pub mod git;
pub mod haiku_breaker;
pub mod haiku_client;
pub mod internal_auth;
pub mod mcp;
pub mod meta_cost;
pub mod metrics;
pub mod model_catalog;
pub mod permission_clamp;
pub mod pricing;
pub mod project_peers;
pub mod prompts;
pub mod provider_caches;
pub mod provider_sessions;
pub mod providers_health;
pub mod remote;
pub mod routing;
pub mod session_runtime;
pub mod spawn;
pub mod startup;
pub mod telemetry;
pub mod turn_scope;
pub mod user_memory;

// Old paths of the modules that moved into topic folders, kept while other
// code still names them.
pub use agents::{accounts, codex_toml, provider_inspector, python_runtime};
pub use browser::url_policy as browser_url;
pub use execution::{container, target as exec_target};
pub use extensions::{command_catalog, library, plugins, templates};
#[cfg(any(test, feature = "test-util"))]
pub use git::test_server as git_http_test;
pub use git::{clone, worktree};
pub use mcp::{
    auth as mcp_auth, gateway as mcp_gateway, oauth_discovery as mcp_oauth_discovery,
    prober as mcp_prober, registry as mcp_registry, secrets as mcp_secrets,
    spawn_config as mcp_dispatch, status as mcp_status,
};
pub use startup::{legacy_home as migration, model_names as session_migrations, private_data};
