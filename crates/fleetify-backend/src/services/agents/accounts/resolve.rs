//! Which account a session runs as, whether a user may use it, and the
//! environment and sign-in state that follow from it.

use super::*;

/// Is `account_id` the synthetic System account (or absent ⇒ System)?
pub fn is_system(account_id: Option<&str>) -> bool {
    matches!(account_id, None | Some(SYSTEM_ACCOUNT_ID) | Some(""))
}

/// Fetch a single account row by id (System / NULL ⇒ `None`).
pub async fn get(pool: &SqlitePool, account_id: &str) -> Result<Option<Account>, AccountError> {
    if is_system(Some(account_id)) {
        return Ok(None);
    }
    let row = sqlx::query_as::<_, Account>("SELECT * FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

/// The managed account `account_id`, if `user_id` may act on it: one of
/// theirs, or an unclaimed one (`user_id` NULL), which [`list`] shows every
/// user. Another user's account is [`AccountError::NotFound`], as is an id
/// no row has.
pub(super) async fn owned(
    pool: &SqlitePool,
    account_id: &str,
    user_id: &str,
) -> Result<Account, AccountError> {
    let acc = get(pool, account_id).await?.ok_or(AccountError::NotFound)?;
    match acc.user_id.as_deref() {
        Some(owner) if owner != user_id => Err(AccountError::NotFound),
        _ => Ok(acc),
    }
}

/// Whether `name` is one folder name an account dir may have: not empty, not
/// `.` or `..`, and with no path separator or `:` (which Windows could read
/// as a drive). Joined to the home folder or the accounts folder, it stays
/// inside it.
fn is_one_folder(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':'])
}

/// Whether a session of `user_id` may run on `account_id`: the System
/// account (`None`, empty or [`SYSTEM_ACCOUNT_ID`]), a config dir in the
/// home folder (`dir:<name>`, one folder name, with no `:` that Windows could
/// read as a drive), or a managed account
/// [`owned`] by the user. Anything else is [`AccountError::NotFound`].
pub async fn usable_by(
    pool: &SqlitePool,
    account_id: Option<&str>,
    user_id: &str,
) -> Result<(), AccountError> {
    let Some(id) = account_id.filter(|id| !is_system(Some(id))) else {
        return Ok(());
    };
    if let Some(name) = id.strip_prefix(DISCOVERED_PREFIX) {
        return if is_one_folder(name) {
            Ok(())
        } else {
            Err(AccountError::NotFound)
        };
    }
    owned(pool, id, user_id).await.map(|_| ())
}

/// Resolve a session's `account_id` to a CLI HOME override — used ONLY by the
/// antigravity bridge for its in-process disk reads. `None` for System, a
/// NULL/unknown id, an HTTP account, or a config-dir agent (which isolates via
/// an env var, not a HOME swap — see [`resolve_env`]).
pub async fn resolve_home(pool: &SqlitePool, account_id: Option<&str>) -> Option<PathBuf> {
    let id = account_id?;
    if is_system(Some(id)) || id.starts_with(DISCOVERED_PREFIX) {
        return None;
    }
    if config_dir_spec(account_provider(pool, id).await.as_deref().unwrap_or("")).is_some() {
        return None;
    }
    let acc = get(pool, id).await.ok().flatten()?;
    acc.home_dir.map(PathBuf::from)
}

/// Provider id of a managed account (for resolve_home's config-dir check).
async fn account_provider(pool: &SqlitePool, account_id: &str) -> Option<String> {
    get(pool, account_id)
        .await
        .ok()
        .flatten()
        .map(|a| a.provider_id)
}

/// Resolve a session's account to the env vars the spawned subprocess needs so
/// it reads that account's credentials. Empty for the System account.
///
/// Resolution of `account_id`:
///   * `Some("system")` ⇒ explicit System (empty env).
///   * `Some(specific)` ⇒ that pinned account.
///   * `None` ⇒ **the provider's current main account** — so setting a main
///     account takes effect for every session (existing chats, Fleet, new) that
///     didn't pin a specific one. The claude bridge handles the resulting
///     resume mismatch by checking the account's own config dir and starting
///     fresh there if needed (no "No conversation found").
///
/// For **config-dir agents** (claude/codex) the env is `CLAUDE_CONFIG_DIR=<dir>`
/// (a discovered `~/.claude-N` or a managed dir); for **HOME-isolation agents**
/// it's the full HOME/XDG/AppData bundle from [`account_env`].
pub async fn resolve_env(
    pool: &SqlitePool,
    provider_id: &str,
    account_id: Option<&str>,
    user_id: &str,
) -> Vec<(String, String)> {
    let effective: String = match account_id {
        Some(id) if is_system(Some(id)) => return Vec::new(), // explicit System
        Some(id) => id.to_string(),
        None => match default_account_for(pool, provider_id, user_id).await {
            Some(d) => d,
            None => return Vec::new(), // main is System
        },
    };
    let id = effective.as_str();
    // Discovered on-disk config dir: `dir:.claude-2` → CLAUDE_CONFIG_DIR.
    if let Some(name) = id.strip_prefix(DISCOVERED_PREFIX) {
        if !is_one_folder(name) {
            return Vec::new();
        }
        if let Some((env_var, _)) = config_dir_spec(provider_id) {
            let dir = fleetify_core::user_home().join(name);
            return vec![(env_var.to_string(), dir.to_string_lossy().into_owned())];
        }
        return Vec::new();
    }
    // Managed (DB) account.
    let Some(acc) = get(pool, id).await.ok().flatten() else {
        return Vec::new();
    };
    let Some(home) = acc.home_dir else {
        return Vec::new();
    };
    if let Some((env_var, _)) = config_dir_spec(provider_id) {
        // The managed dir IS the agent's config dir.
        vec![(env_var.to_string(), home)]
    } else {
        account_env(Path::new(&home))
    }
}

/// Is a CLI account signed in? `env` is what the agent runs with for that
/// account (empty for System): its own status command and credential checks
/// run against it (`providers::cli_auth`), the same rules as the Settings
/// scan. `false` for unknown or HTTP providers and uninstalled agents.
pub(super) async fn cli_authenticated(provider_id: &str, env: Vec<(String, String)>) -> bool {
    use crate::providers::cli_auth;
    let Some(spec) = crate::providers::find_agent(provider_id) else {
        return false;
    };
    let system = env.is_empty();
    let ctx = if system {
        cli_auth::AuthCtx::system()
    } else {
        cli_auth::AuthCtx::with_env(env)
    };
    let bin = cli_auth::detect_install(spec).await;
    // The System account also answers to the agent's own last word, as the
    // Settings scan does (`cli_auth::sign_in_rejected`).
    cli_auth::agent_signed_in(spec, bin.as_deref(), &ctx).await
        && !(system && cli_auth::sign_in_rejected(spec, &ctx))
}

/// Where a CLI account's agent keeps its login, and the env that points the
/// agent there; `None` for the System account (the real HOME and the
/// inherited environment). A discovered account (`dir:.claude-2`) is that
/// dir; a managed one lives under `fleetify_home()/accounts/`. Used to run an
/// account's login and to check it, matching [`resolve_env`] at dispatch.
pub fn login_target(
    provider_id: &str,
    account_id: Option<&str>,
) -> Option<(PathBuf, Vec<(String, String)>)> {
    let id = account_id.filter(|a| !is_system(Some(a)))?;
    // Each name joined to a folder is one folder name, so the result stays
    // in it: the shell creates this folder for a login.
    let home = match id.strip_prefix(DISCOVERED_PREFIX) {
        Some(name) if is_one_folder(name) => fleetify_core::user_home().join(name),
        None if is_one_folder(id) && is_one_folder(provider_id) => {
            account_home_dir(provider_id, id)
        }
        _ => return None,
    };
    let env = account_dir_env(provider_id, &home);
    Some((home, env))
}

/// Is `provider_id`'s agent signed in for `account_id` (System when `None`)?
/// One agent, one account: what a running sign-in polls.
pub async fn account_signed_in(provider_id: &str, account_id: Option<&str>) -> bool {
    let env = login_target(provider_id, account_id)
        .map(|(_, env)| env)
        .unwrap_or_default();
    cli_authenticated(provider_id, env).await
}

/// The account kind a provider defaults to: CLI agents → `Cli`, everything
/// else → `Http`.
pub fn default_kind(provider_id: &str) -> AccountKind {
    if crate::providers::find_agent(provider_id).is_some() {
        AccountKind::Cli
    } else {
        AccountKind::Http
    }
}
