//! The environment that points an agent at an account's own home.

use super::*;

/// Absolute path to a CLI account's isolated fake HOME.
/// `fleetify_home()/accounts/<provider_id>/<account_id>/`.
pub fn account_home_dir(provider_id: &str, account_id: &str) -> PathBuf {
    fleetify_core::fleetify_home()
        .join("accounts")
        .join(provider_id)
        .join(account_id)
}

/// The env-var bundle that relocates a CLI agent's entire credential surface
/// to an isolated `home`. Provider-independent on purpose — setting an env var
/// an agent ignores is harmless, and covering every layout (HOME, XDG, Windows
/// AppData) in one place means no bridge has to special-case isolation.
///
/// Covers: `HOME` / `USERPROFILE` (the base), `XDG_CONFIG_HOME` /
/// `XDG_DATA_HOME` (opencode, claude's `~/.config/anthropic`), and on Windows
/// `APPDATA` / `LOCALAPPDATA` (cursor, github-copilot, hermes).
pub fn account_env(home: &Path) -> Vec<(String, String)> {
    let h = home.to_string_lossy().into_owned();
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut env = vec![
        ("HOME".to_string(), h.clone()),
        ("USERPROFILE".to_string(), h.clone()),
        (
            "XDG_CONFIG_HOME".to_string(),
            home.join(".config").to_string_lossy().into_owned(),
        ),
        (
            "XDG_DATA_HOME".to_string(),
            home.join(".local")
                .join("share")
                .to_string_lossy()
                .into_owned(),
        ),
    ];
    #[cfg(windows)]
    {
        env.push((
            "APPDATA".to_string(),
            home.join("AppData")
                .join("Roaming")
                .to_string_lossy()
                .into_owned(),
        ));
        env.push((
            "LOCALAPPDATA".to_string(),
            home.join("AppData")
                .join("Local")
                .to_string_lossy()
                .into_owned(),
        ));
    }
    env
}

/// The env a CLI account's agent runs with, from its home dir: the config-dir
/// env var for Claude / Codex (the dir IS the config dir), else the full
/// HOME/XDG bundle. Mirrors [`resolve_env`].
pub(super) fn account_dir_env(provider_id: &str, dir: &Path) -> Vec<(String, String)> {
    match config_dir_spec(provider_id) {
        Some((env_var, _)) => vec![(env_var.to_string(), dir.to_string_lossy().into_owned())],
        None => account_env(dir),
    }
}
