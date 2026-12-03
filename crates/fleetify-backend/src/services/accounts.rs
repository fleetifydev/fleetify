//! Multiple accounts per provider/agent.
//!
//! A provider/agent can have several identities. Two flavors:
//!
//! * **CLI agent** (`claude`, `codex`, `kimi`, …): isolated by pointing the
//!   spawned subprocess at a private fake HOME via [`account_env`]. Each
//!   account's credentials live under
//!   `fleetify_home()/accounts/<provider_id>/<account_id>/`, written there by
//!   the agent's own login flow (run in a PTY with the same env override).
//! * **HTTP provider** (`openai`, `deepseek`, …): a labeled API key in the OS
//!   keychain (stored shell-side, keyed by the account `id`).
//!
//! The pre-existing, out-of-Fleetify login is surfaced as a synthetic
//! **System** account (id [`SYSTEM_ACCOUNT_ID`]) — the real HOME for CLI, the
//! legacy keychain key for HTTP. It is never a DB row, always listed first,
//! and can never be deleted. A `NULL` `session.account_id` resolves to it.

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

use crate::models::account::{Account, AccountCreate, AccountKind, AccountView, SYSTEM_ACCOUNT_ID};

/// Errors the accounts service can raise; the router maps these to HTTP codes.
#[derive(Debug)]
pub enum AccountError {
    /// Account is still referenced by a live session and `force` was not set.
    InUse(usize),
    /// No such account row.
    NotFound,
    /// The System account cannot be created, deleted, or renamed.
    SystemImmutable,
    Db(sqlx::Error),
    Io(std::io::Error),
}

impl From<sqlx::Error> for AccountError {
    fn from(e: sqlx::Error) -> Self {
        AccountError::Db(e)
    }
}
impl From<std::io::Error> for AccountError {
    fn from(e: std::io::Error) -> Self {
        AccountError::Io(e)
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccountError::InUse(n) => write!(f, "account is in use by {n} session(s)"),
            AccountError::NotFound => write!(f, "account not found"),
            AccountError::SystemImmutable => write!(f, "the System account cannot be modified"),
            AccountError::Db(e) => write!(f, "db error: {e}"),
            AccountError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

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
async fn owned(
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
async fn cli_authenticated(provider_id: &str, env: Vec<(String, String)>) -> bool {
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

/// The env a CLI account's agent runs with, from its home dir: the config-dir
/// env var for Claude / Codex (the dir IS the config dir), else the full
/// HOME/XDG bundle. Mirrors [`resolve_env`].
fn account_dir_env(provider_id: &str, dir: &Path) -> Vec<(String, String)> {
    match config_dir_spec(provider_id) {
        Some((env_var, _)) => vec![(env_var.to_string(), dir.to_string_lossy().into_owned())],
        None => account_env(dir),
    }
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

/// The variable that points Claude Code at a config dir.
pub const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// The name of Claude Code's System config dir in the home folder.
const CLAUDE_CONFIG_BASENAME: &str = ".claude";

/// Agents that support a native *config-directory* env var (so multiple
/// accounts live in separate config dirs instead of separate fake HOMEs).
/// Returns `(env_var, primary_basename)`. Claude reads `CLAUDE_CONFIG_DIR`
/// (`~/.claude`, `~/.claude-2`, …); Codex reads `CODEX_HOME` (`~/.codex`).
/// `None` ⇒ the agent isolates via a HOME override instead.
pub fn config_dir_spec(provider_id: &str) -> Option<(&'static str, &'static str)> {
    match provider_id {
        // Accept the legacy "claude" id too — config dirs predate the rename.
        "claude" | "claude-code" => Some((CLAUDE_CONFIG_DIR, CLAUDE_CONFIG_BASENAME)),
        "codex-cli" => Some(("CODEX_HOME", ".codex")),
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
fn friendly_label(provider_id: &str, config_dir: Option<&Path>) -> Option<String> {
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

/// The provider's main account id to pin a NEW session to — the non-System
/// default if one is set, else `None` (use System). Called at session creation
/// so the account is fixed for the session's life and its conversation history
/// always lives in the same config dir.
pub async fn default_account_for(
    pool: &SqlitePool,
    provider_id: &str,
    user_id: &str,
) -> Option<String> {
    match default_account_id(pool, provider_id, user_id).await {
        Some(d) if !is_system(Some(&d)) => Some(d),
        _ => None,
    }
}

/// Read the per-provider default-account override (any account id, or `None`
/// ⇒ System is default).
async fn default_account_id(pool: &SqlitePool, provider_id: &str, user_id: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT account_id FROM provider_default_account \
         WHERE provider_id = ? AND (user_id = ? OR user_id IS NULL) LIMIT 1",
    )
    .bind(provider_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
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

/// List every account for a provider — the synthetic System account first,
/// then the user's saved accounts (oldest first). `authenticated` is computed
/// for CLI accounts (indicator check vs. each home); HTTP `authenticated` is
/// left `false` here and resolved shell-side from keychain key presence.
pub async fn list(
    pool: &SqlitePool,
    provider_id: &str,
    user_id: &str,
) -> Result<Vec<AccountView>, AccountError> {
    let rows = sqlx::query_as::<_, Account>(
        "SELECT * FROM accounts WHERE provider_id = ? AND (user_id = ? OR user_id IS NULL) \
         ORDER BY created_at ASC",
    )
    .bind(provider_id)
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    let kind = default_kind(provider_id);
    // The default is whatever the override table says, else System.
    let default_id = default_account_id(pool, provider_id, user_id)
        .await
        .unwrap_or_else(|| SYSTEM_ACCOUNT_ID.to_string());

    // Every CLI account is checked at once: Claude Code and Codex answer
    // through their own status commands (~0.2 s each).
    let is_cli = matches!(kind, AccountKind::Cli);
    let discovered = discovered_config_dirs(provider_id);
    let system_check = async { is_cli && cli_authenticated(provider_id, Vec::new()).await };
    let discovered_checks = futures_util::future::join_all(
        discovered
            .iter()
            .map(|(_, dir)| cli_authenticated(provider_id, account_dir_env(provider_id, dir))),
    );
    let row_checks = futures_util::future::join_all(rows.iter().map(|r| async move {
        match (AccountKind::parse_kind(&r.kind), r.home_dir.as_deref()) {
            (AccountKind::Cli, Some(h)) => {
                cli_authenticated(provider_id, account_dir_env(provider_id, Path::new(h))).await
            }
            _ => false,
        }
    }));
    let (system_authed, discovered_authed, rows_authed) =
        tokio::join!(system_check, discovered_checks, row_checks);

    let mut out = Vec::with_capacity(rows.len() + discovered.len() + 1);
    // Synthetic System account. Its friendly label is the signed-in email.
    let system_email = friendly_label(provider_id, None);
    out.push(AccountView {
        id: SYSTEM_ACCOUNT_ID.to_string(),
        provider_id: provider_id.to_string(),
        label: system_email.clone().unwrap_or_else(|| "System".to_string()),
        detail: system_email.as_ref().map(|_| "System".to_string()),
        kind: kind.as_str().to_string(),
        is_default: default_id == SYSTEM_ACCOUNT_ID,
        authenticated: system_authed,
        system: true,
    });

    // Auto-detected sibling config dirs (e.g. ~/.claude-2, ~/.claude-3) the user
    // already created with CLAUDE_CONFIG_DIR. Not DB rows — id is `dir:<name>`.
    // The label is the dir's signed-in email; can be made default via override.
    for ((name, dir), authed) in discovered.into_iter().zip(discovered_authed) {
        let id = format!("{DISCOVERED_PREFIX}{name}");
        let email = friendly_label(provider_id, Some(&dir));
        out.push(AccountView {
            is_default: default_id == id,
            id,
            provider_id: provider_id.to_string(),
            label: email.clone().unwrap_or_else(|| name.clone()),
            detail: Some(name),
            kind: kind.as_str().to_string(),
            authenticated: authed,
            system: false,
        });
    }

    for (r, authenticated) in rows.into_iter().zip(rows_authed) {
        // For CLI accounts, prefer the signed-in email; keep the user's label as
        // the detail line so a renamed account still shows who it is.
        let email = match AccountKind::parse_kind(&r.kind) {
            AccountKind::Cli => r
                .home_dir
                .as_deref()
                .and_then(|h| friendly_label(provider_id, Some(Path::new(h)))),
            AccountKind::Http => None,
        };
        out.push(AccountView {
            is_default: default_id == r.id,
            label: email.clone().unwrap_or_else(|| r.label.clone()),
            detail: email.as_ref().map(|_| r.label.clone()),
            id: r.id,
            provider_id: r.provider_id,
            kind: r.kind,
            authenticated,
            system: false,
        });
    }
    Ok(out)
}

/// Create a new account row. For CLI accounts, also create the isolated HOME
/// dir so the login flow can write into it. Does NOT make it the default.
pub async fn create(
    pool: &SqlitePool,
    provider_id: &str,
    body: &AccountCreate,
    user_id: &str,
) -> Result<Account, AccountError> {
    let kind = body
        .kind
        .as_deref()
        .map(AccountKind::parse_kind)
        .unwrap_or_else(|| default_kind(provider_id));
    let id = uuid::Uuid::new_v4().to_string();
    let created_at = chrono::Utc::now().to_rfc3339();

    let home_dir = match kind {
        AccountKind::Cli => {
            let dir = account_home_dir(provider_id, &id);
            // The home holds the account's sign-in: private, as is the
            // folder of all accounts.
            fleetify_core::private_fs::ensure_private_dir(&dir)?;
            if let Some(accounts) = dir.parent().and_then(Path::parent) {
                let _ = fleetify_core::private_fs::restrict_dir(
                    accounts,
                    fleetify_core::private_fs::Links::Skip,
                );
            }
            Some(dir.to_string_lossy().into_owned())
        }
        AccountKind::Http => None,
    };

    sqlx::query(
        "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
         VALUES (?,?,?,?,?,?,0,?)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(provider_id)
    .bind(body.label.trim())
    .bind(kind.as_str())
    .bind(&home_dir)
    .bind(&created_at)
    .execute(pool)
    .await?;

    Ok(Account {
        id,
        user_id: Some(user_id.to_string()),
        provider_id: provider_id.to_string(),
        label: body.label.trim().to_string(),
        kind: kind.as_str().to_string(),
        home_dir,
        is_default: false,
        created_at,
    })
}

/// Rename `user_id`'s account ([`owned`]). The System account cannot be
/// renamed.
pub async fn rename(
    pool: &SqlitePool,
    account_id: &str,
    label: &str,
    user_id: &str,
) -> Result<(), AccountError> {
    if is_system(Some(account_id)) {
        return Err(AccountError::SystemImmutable);
    }
    owned(pool, account_id, user_id).await?;
    let res = sqlx::query("UPDATE accounts SET label = ? WHERE id = ?")
        .bind(label.trim())
        .bind(account_id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AccountError::NotFound);
    }
    Ok(())
}

/// Count non-archived sessions still bound to an account.
async fn sessions_using(pool: &SqlitePool, account_id: &str) -> Result<usize, AccountError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sessions WHERE account_id = ? AND archived_at IS NULL",
    )
    .bind(account_id)
    .fetch_one(pool)
    .await?;
    Ok(n as usize)
}

/// Delete `user_id`'s account ([`owned`]). Refuses (`InUse`) when a live
/// session references it unless `force`, in which case those sessions fall
/// back to System (`account_id = NULL`). Removes the CLI home dir; the HTTP
/// keychain entry is cleared shell-side by the IPC caller.
pub async fn delete(
    pool: &SqlitePool,
    account_id: &str,
    user_id: &str,
    force: bool,
) -> Result<(), AccountError> {
    if is_system(Some(account_id)) {
        return Err(AccountError::SystemImmutable);
    }
    let acc = owned(pool, account_id, user_id).await?;

    let in_use = sessions_using(pool, account_id).await?;
    if in_use > 0 {
        if !force {
            return Err(AccountError::InUse(in_use));
        }
        sqlx::query("UPDATE sessions SET account_id = NULL WHERE account_id = ?")
            .bind(account_id)
            .execute(pool)
            .await?;
    }

    // The isolated home goes first: it holds the account's sign-in. When it
    // was removed after the row with the error ignored, a locked file (a
    // CLI still running on Windows) left the credentials on disk with no
    // account in the app to delete them through. Now the account stays,
    // and deleting it again finishes the job. A home already gone is fine.
    if let Some(home) = acc.home_dir.clone() {
        let removed = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(home))
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)));
        match removed {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AccountError::Io(e)),
        }
    }

    sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Make `account_id` the provider's default. Works for ANY account the user
/// may use ([`usable_by`]) — System, a discovered `dir:.claude-2`, or one of
/// their managed accounts — by upserting the per-provider override row (one
/// per user+provider).
pub async fn set_default(
    pool: &SqlitePool,
    provider_id: &str,
    account_id: &str,
    user_id: &str,
) -> Result<(), AccountError> {
    usable_by(pool, Some(account_id), user_id).await?;
    sqlx::query(
        "INSERT INTO provider_default_account (user_id, provider_id, account_id) \
         VALUES (?, ?, ?) \
         ON CONFLICT(user_id, provider_id) DO UPDATE SET account_id = excluded.account_id",
    )
    .bind(user_id)
    .bind(provider_id)
    .bind(account_id)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// A CLI account's home holds its sign-in: it, and the folder of all
    /// accounts, are the user's alone, whatever the umask.
    #[cfg(unix)]
    // The env lock is held across the create: it reads FLEETIFY_HOME.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_cli_account_home_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let _lock = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _restore = crate::test_support::RestoreEnv::saving(&["FLEETIFY_HOME"]);
        std::env::set_var("FLEETIFY_HOME", tmp.path());
        let body = super::AccountCreate {
            label: "Work".into(),
            kind: Some("cli".into()),
        };

        let account = super::create(&pool, "claude-code", &body, "u1")
            .await
            .unwrap();

        let home = std::path::PathBuf::from(account.home_dir.expect("a CLI account has a home"));
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home), 0o700, "the account's home");
        assert_eq!(
            mode(&tmp.path().join("accounts")),
            0o700,
            "the accounts folder"
        );
    }

    #[tokio::test]
    async fn deleting_an_account_removes_its_home_and_keeps_it_when_that_fails() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let insert = |id: &'static str, home: String| {
            let pool = pool.clone();
            async move {
                sqlx::query(
                    "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
                     VALUES (?,'u1','claude-code','Work','cli',?,0,'2026-01-01T00:00:00Z')",
                )
                .bind(id)
                .bind(home)
                .execute(&pool)
                .await
                .unwrap();
            }
        };

        let home = dir.path().join("acc-ok");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        insert("acc-ok", home.to_string_lossy().into_owned()).await;
        delete(&pool, "acc-ok", "u1", false).await.unwrap();
        assert!(!home.exists(), "the sign-in is gone with the account");
        assert!(get(&pool, "acc-ok").await.unwrap().is_none());

        // A home that is already gone doesn't block the delete.
        insert(
            "acc-gone",
            dir.path().join("never-made").to_string_lossy().into_owned(),
        )
        .await;
        delete(&pool, "acc-gone", "u1", false).await.unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = dir.path().join("locked");
            let home = locked.join("acc-stuck");
            std::fs::create_dir_all(home.join(".claude")).unwrap();
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o555)).unwrap();
            let removable = std::fs::create_dir(home.join("probe")).is_ok();
            if !removable {
                insert("acc-stuck", home.to_string_lossy().into_owned()).await;
                let err = delete(&pool, "acc-stuck", "u1", false).await.unwrap_err();
                assert!(matches!(err, AccountError::Io(_)), "{err}");
                assert!(
                    get(&pool, "acc-stuck").await.unwrap().is_some(),
                    "kept, so deleting it again can finish"
                );
            }
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    use super::*;

    #[test]
    fn login_target_points_each_account_at_its_own_home() {
        assert!(login_target("claude-code", None).is_none());
        assert!(login_target("claude-code", Some("system")).is_none());
        // A discovered config dir is passed to Claude as its config dir.
        let (home, env) = login_target("claude-code", Some("dir:.claude-2")).unwrap();
        assert!(home.ends_with(".claude-2"));
        assert_eq!(
            env,
            vec![(
                "CLAUDE_CONFIG_DIR".to_string(),
                home.to_string_lossy().into_owned()
            )]
        );
        // A HOME-isolated agent gets the whole HOME bundle.
        let (home, env) = login_target("grok-build", Some("acc-1")).unwrap();
        assert!(home.ends_with("accounts/grok-build/acc-1"));
        assert!(env
            .iter()
            .any(|(k, v)| k == "HOME" && *v == home.to_string_lossy()));
    }

    #[test]
    fn account_env_relocates_home_and_xdg() {
        let home = PathBuf::from("/tmp/acct/abc");
        let env = account_env(&home);
        let map: std::collections::HashMap<_, _> = env.into_iter().collect();
        assert_eq!(map.get("HOME").unwrap(), "/tmp/acct/abc");
        assert_eq!(map.get("USERPROFILE").unwrap(), "/tmp/acct/abc");
        // Built with the same joins the code uses rather than hardcoded
        // POSIX strings: `Path::join` emits `\` on Windows, and CI runs the
        // Rust job on windows-latest, so a literal "/…/.config" only ever
        // held on the maintainer's Linux machine.
        assert_eq!(
            map.get("XDG_CONFIG_HOME").unwrap(),
            &home.join(".config").to_string_lossy().into_owned()
        );
        assert_eq!(
            map.get("XDG_DATA_HOME").unwrap(),
            &home
                .join(".local")
                .join("share")
                .to_string_lossy()
                .into_owned()
        );
    }

    #[test]
    fn is_system_covers_null_and_sentinel() {
        assert!(is_system(None));
        assert!(is_system(Some("system")));
        assert!(is_system(Some("")));
        assert!(!is_system(Some("abc-123")));
    }

    #[test]
    fn default_kind_classifies_cli_vs_http() {
        assert_eq!(default_kind("claude-code"), AccountKind::Cli);
        assert_eq!(default_kind("openai"), AccountKind::Http);
        assert_eq!(default_kind("unknown-xyz"), AccountKind::Http);
    }

    #[test]
    fn config_dir_agents_use_native_env_var() {
        assert_eq!(
            config_dir_spec("claude-code"),
            Some(("CLAUDE_CONFIG_DIR", ".claude"))
        );
        assert_eq!(config_dir_spec("codex-cli"), Some(("CODEX_HOME", ".codex")));
        // Kimi/agy isolate via HOME, not a config-dir env var.
        assert!(config_dir_spec("kimi-code").is_none());
        assert!(config_dir_spec("antigravity-cli").is_none());
    }

    /// L-11: the System account of a config-dir agent is where its variable
    /// points when Fleetify's environment sets it, and `~/<basename>`
    /// otherwise, per agent.
    #[test]
    fn the_system_config_dir_follows_the_agents_variable() {
        let home = tempfile::tempdir().unwrap();
        // `CLAUDE_CONFIG_DIR` is unset by the pin, and Codex's variable here.
        let _pin = crate::test_support::PinnedHome::new(home.path());
        let _codex = crate::test_support::RestoreEnv::saving(&["CODEX_HOME"]);
        std::env::remove_var("CODEX_HOME");

        let claude = home.path().join(".claude");
        assert_eq!(system_config_dir("claude-code"), Some(claude.clone()));
        assert_eq!(system_config_dir("claude"), Some(claude.clone()));
        assert_eq!(
            system_config_dir("codex-cli"),
            Some(home.path().join(".codex"))
        );

        let work = home.path().join("configs").join("work");
        std::env::set_var("CLAUDE_CONFIG_DIR", &work);
        assert_eq!(system_config_dir("claude-code"), Some(work));
        assert_eq!(
            system_config_dir("codex-cli"),
            Some(home.path().join(".codex")),
            "another agent's variable is its own"
        );

        // Set to nothing is not set.
        std::env::set_var("CLAUDE_CONFIG_DIR", "");
        assert_eq!(system_config_dir("claude-code"), Some(claude));

        // An agent that isolates by HOME has no such dir.
        assert_eq!(system_config_dir("kimi-code"), None);
    }

    /// The "set main account" + "no conversation lost" model: the account is
    /// PINNED at session creation (via `default_account_for`), and `resolve_env`
    /// stays static — a NULL/legacy session always resolves to System so its
    /// Claude conversation history (in the System config dir) keeps resuming.
    #[tokio::test]
    async fn null_account_follows_main_dynamically() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        // A managed claude account pointing at a fake config dir.
        sqlx::query(
            "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
             VALUES ('acc1','u1','claude-code','Work','cli','/tmp/acc1',0,'2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // No main set → NULL resolves to System (empty env).
        assert!(resolve_env(&pool, "claude-code", None, "u1")
            .await
            .is_empty());

        // Make acc1 the main account.
        set_default(&pool, "claude-code", "acc1", "u1")
            .await
            .unwrap();

        // NULL now follows the main dynamically → CLAUDE_CONFIG_DIR=/tmp/acc1,
        // so every un-pinned chat + Fleet uses the new account.
        assert_eq!(
            resolve_env(&pool, "claude-code", None, "u1").await,
            vec![("CLAUDE_CONFIG_DIR".to_string(), "/tmp/acc1".to_string())]
        );
        // Explicit System overrides the main (stays on System).
        assert!(resolve_env(&pool, "claude-code", Some("system"), "u1")
            .await
            .is_empty());
        // An explicit pinned account always wins.
        assert_eq!(
            resolve_env(&pool, "claude-code", Some("acc1"), "u1").await,
            vec![("CLAUDE_CONFIG_DIR".to_string(), "/tmp/acc1".to_string())]
        );
    }

    async fn pool_with_accounts() -> sqlx::SqlitePool {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        for (id, user) in [
            ("acc-u1", Some("u1")),
            ("acc-u2", Some("u2")),
            ("acc-old", None),
        ] {
            sqlx::query(
                "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
                 VALUES (?,?,'openai','L','http',NULL,0,'2026-01-01T00:00:00Z')",
            )
            .bind(id)
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        }
        pool
    }

    #[tokio::test]
    async fn another_users_account_cant_be_renamed_deleted_or_made_main() {
        let pool = pool_with_accounts().await;
        assert!(matches!(
            rename(&pool, "acc-u2", "Mine now", "u1").await,
            Err(AccountError::NotFound)
        ));
        assert!(matches!(
            delete(&pool, "acc-u2", "u1", true).await,
            Err(AccountError::NotFound)
        ));
        assert!(matches!(
            set_default(&pool, "openai", "acc-u2", "u1").await,
            Err(AccountError::NotFound)
        ));
        let row = get(&pool, "acc-u2").await.unwrap().expect("still there");
        assert_eq!(row.label, "L");
        assert_eq!(default_account_id(&pool, "openai", "u1").await, None);

        // The owner can, and so can anyone with an unclaimed one.
        rename(&pool, "acc-u2", "Work", "u2").await.unwrap();
        set_default(&pool, "openai", "acc-old", "u1").await.unwrap();
        delete(&pool, "acc-u2", "u2", false).await.unwrap();
        delete(&pool, "acc-old", "u1", false).await.unwrap();
    }

    #[tokio::test]
    async fn an_account_dir_is_one_folder_wherever_it_is_used() {
        let pool = pool_with_accounts().await;
        let bad = [
            "dir:", "dir:.", "dir:..", "dir:../x", "dir:a/b", "dir:a\\b", "dir:C:x",
        ];
        for id in bad {
            assert!(login_target("claude-code", Some(id)).is_none(), "{id}");
            assert!(
                resolve_env(&pool, "claude-code", Some(id), "u1")
                    .await
                    .is_empty(),
                "{id}"
            );
        }
        // A managed account's id is a folder name too.
        for id in ["..", "../x", "a/b", "C:x"] {
            assert!(login_target("opencode", Some(id)).is_none(), "{id}");
        }
        assert!(login_target("claude-code", Some("dir:.claude-2")).is_some());
        assert!(
            !resolve_env(&pool, "claude-code", Some("dir:.claude-2"), "u1")
                .await
                .is_empty()
        );
        assert!(login_target("opencode", Some("2f1c0c2e-acc0-4d1e-9a51-0e6f3c0b2a11")).is_some());
    }

    #[tokio::test]
    async fn a_session_can_use_only_its_users_accounts() {
        let pool = pool_with_accounts().await;
        for usable in [
            None,
            Some(""),
            Some(SYSTEM_ACCOUNT_ID),
            Some("acc-u1"),
            Some("acc-old"),
            Some("dir:.claude-2"),
        ] {
            assert!(usable_by(&pool, usable, "u1").await.is_ok(), "{usable:?}");
        }
        for refused in [
            "acc-u2",
            "no-such-account",
            "dir:",
            "dir:..",
            "dir:.",
            "dir:../.claude",
            "dir:a/b",
            "dir:a\\b",
            "dir:C:x",
            "dir:a:b",
        ] {
            assert!(
                matches!(
                    usable_by(&pool, Some(refused), "u1").await,
                    Err(AccountError::NotFound)
                ),
                "{refused}"
            );
        }
    }
}
