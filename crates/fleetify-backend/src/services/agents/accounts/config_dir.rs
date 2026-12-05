//! Agents that keep an account in a config dir of their own (`CLAUDE_CONFIG_DIR`,
//! `CODEX_HOME`), and the config dirs found on disk.

use super::*;

/// The variable that points Claude Code at a config dir.
pub const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// The name of Claude Code's System config dir in the home folder.
const CLAUDE_CONFIG_BASENAME: &str = ".claude";

/// The variable that points Codex at its home, and the name of Codex's
/// System config dir in the home folder.
pub(super) const CODEX_HOME: &str = "CODEX_HOME";

const CODEX_HOME_BASENAME: &str = ".codex";

/// Agents that support a native *config-directory* env var (so multiple
/// accounts live in separate config dirs instead of separate fake HOMEs).
/// Returns `(env_var, primary_basename)`. Claude reads `CLAUDE_CONFIG_DIR`
/// (`~/.claude`, `~/.claude-2`, …); Codex reads `CODEX_HOME` (`~/.codex`).
/// `None` ⇒ the agent isolates via a HOME override instead.
pub fn config_dir_spec(provider_id: &str) -> Option<(&'static str, &'static str)> {
    match provider_id {
        // Accept the legacy "claude" id too — config dirs predate the rename.
        "claude" | "claude-code" => Some((CLAUDE_CONFIG_DIR, CLAUDE_CONFIG_BASENAME)),
        "codex-cli" => Some((CODEX_HOME, CODEX_HOME_BASENAME)),
        _ => None,
    }
}

/// The config dir of the System account of a config-dir agent
/// ([`config_dir_spec`]): the folder the agent's variable names when
/// Fleetify's environment sets it, else `~/<basename>`. `None` for an agent
/// that isolates by HOME instead.
///
/// The System account runs the agent with no variable of its own
/// ([`resolve_env`]), so the agent inherits Fleetify's, and keeps its
/// sessions where this says. A variable set to nothing counts as unset.
pub fn system_config_dir(provider_id: &str) -> Option<PathBuf> {
    let (env_var, basename) = config_dir_spec(provider_id)?;
    Some(config_dir_from(env_var, basename))
}

/// Claude Code's [`system_config_dir`], which it always has: where
/// [`CLAUDE_CONFIG_DIR`] points in Fleetify's environment, else
/// `~/.claude`. For the code that reads Claude Code's files, which has no
/// other answer to fall back on.
pub fn claude_system_config_dir() -> PathBuf {
    config_dir_from(CLAUDE_CONFIG_DIR, CLAUDE_CONFIG_BASENAME)
}

/// Codex's [`system_config_dir`], which it always has: where `CODEX_HOME`
/// points in Fleetify's environment, else `~/.codex`.
pub fn codex_system_config_dir() -> PathBuf {
    config_dir_from(CODEX_HOME, CODEX_HOME_BASENAME)
}

/// The System config dir of an agent whose variable is `env_var`, and
/// whose own dir is `~/<basename>`.
fn config_dir_from(env_var: &str, basename: &str) -> PathBuf {
    env_dir(env_var).unwrap_or_else(|| fleetify_core::user_home().join(basename))
}

/// Where the variable of a config-dir agent ([`config_dir_spec`]) points in
/// Fleetify's environment, which makes that folder the System account's
/// config dir ([`system_config_dir`]). `None` while it is unset or set to
/// nothing, and for an agent that isolates by HOME instead.
pub fn config_dir_override(provider_id: &str) -> Option<PathBuf> {
    let (env_var, _) = config_dir_spec(provider_id)?;
    env_dir(env_var)
}

/// The folder `env_var` names in Fleetify's environment. A variable set to
/// nothing counts as unset.
fn env_dir(env_var: &str) -> Option<PathBuf> {
    std::env::var_os(env_var)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// Prefix that marks a discovered (on-disk, not Fleetify-managed) config-dir
/// account id: `dir:.claude-2`.
pub(crate) const DISCOVERED_PREFIX: &str = "dir:";

/// Best-effort friendly account name read from the agent's on-disk state.
/// Claude stores the signed-in identity in `<config>/.claude.json` (or
/// `~/.claude.json` for the default config) under `oauthAccount.emailAddress`.
/// `config_dir` is the account's config dir (`~/.claude-2`) or `None` for the
/// System account (which reads `~/.claude.json` at the home root).
pub(super) fn friendly_label(provider_id: &str, config_dir: Option<&Path>) -> Option<String> {
    if !matches!(provider_id, "claude" | "claude-code") {
        return None;
    }
    let json_path = match config_dir {
        Some(dir) => dir.join(".claude.json"),
        None => fleetify_core::user_home().join(".claude.json"),
    };
    let raw = std::fs::read_to_string(&json_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    v.get("oauthAccount")
        .and_then(|o| o.get("emailAddress"))
        .and_then(|e| e.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// Scan the user's home for additional config dirs of a config-dir agent —
/// `~/<basename>-<suffix>` siblings of the primary `~/<basename>` (which is the
/// System account). Returns `(dir_name, abs_path)` for each.
pub(crate) fn discovered_config_dirs(provider_id: &str) -> Vec<(String, PathBuf)> {
    let Some((_, basename)) = config_dir_spec(provider_id) else {
        return Vec::new();
    };
    let home = fleetify_core::user_home();
    let prefix = format!("{basename}-"); // e.g. ".claude-"
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&home) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // Match `~/.claude-2`, `~/.claude-work`, … but not the primary
            // `~/.claude` (System) nor unrelated dot-dirs.
            if name.starts_with(&prefix) && e.path().is_dir() {
                out.push((name, e.path()));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
