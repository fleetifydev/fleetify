//! axum routers = the FastAPI router surface. Phase 1c: sessions /
//! messages / events. AppState carries auth + the SessionManager.

pub mod accounts;
pub mod auth;
pub mod browser;
pub mod chat;
pub(crate) mod chat_conn;
pub mod cli_sessions;
pub mod docker;
pub mod events;
pub mod features;
pub mod fleet;
pub mod fs;
pub mod groups;
pub mod internal;
pub mod library;
pub mod marketplace;
pub mod mcp;
pub mod mcp_http;
pub mod messages;
pub mod metrics;
pub mod plugins;
pub mod prompt;
pub mod prompts;
pub mod providers;
pub mod remote;
mod remote_live;
mod remote_mcp;
pub(crate) mod remote_tunnel;
pub mod routing;
pub mod runtime;
pub mod session_backends;
pub mod sessions;
pub mod side_question;
pub mod usage;
pub mod user;
pub mod workspace;

use serde_json::{json, Value};

pub use crate::app_state::AppState;
pub use crate::error::ApiError;

/// The `sh` script the SSH and container file browsers run to list a
/// folder, one `name<TAB>directory|file<TAB>size` line per entry.
/// `cd_target` is already shell-quoted. It globs instead of looping over
/// `$(ls -A)`, which split names with spaces into bogus entries, and
/// prints the tabs itself: GNU and busybox `stat -c` print `\t` as two
/// characters, so every line failed to parse and Linux hosts and
/// containers listed nothing.
pub(crate) fn list_dir_script(cd_target: &str) -> String {
    format!(
        "cd {cd_target} 2>/dev/null || exit 1; \
        for f in .* *; do \
          case \"$f\" in .|..) continue;; esac; \
          [ -e \"$f\" ] || [ -L \"$f\" ] || continue; \
          if [ -d \"$f\" ]; then printf '%s\\tdirectory\\t0\\n' \"$f\"; continue; fi; \
          s=$(stat -c %s -- \"$f\" 2>/dev/null || stat -f %z -- \"$f\" 2>/dev/null || echo 0); \
          printf '%s\\tfile\\t%s\\n' \"$f\" \"$s\"; \
        done"
    )
}

/// Parse [`list_dir_script`]'s output: folders first, then files, each
/// group by name, case-insensitively. Files carry their size.
pub(crate) fn parse_dir_listing(out: &str) -> Vec<Value> {
    let mut entries: Vec<(bool, String, Value)> = out
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (name, kind, size) = (parts.next()?, parts.next()?, parts.next()?);
            if name.is_empty() || name == "." || name == ".." {
                return None;
            }
            let folder = kind.to_lowercase().contains("directory");
            let entry = if folder {
                json!({ "name": name, "type": "folder", "size": null })
            } else {
                let size: i64 = size.trim().parse().unwrap_or(0);
                json!({ "name": name, "type": "file", "size": size })
            };
            Some((folder, name.to_lowercase(), entry))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    entries.into_iter().map(|(_, _, e)| e).collect()
}
