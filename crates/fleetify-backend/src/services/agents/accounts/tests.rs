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
