use super::install::{
    hint_with_path, installer_paths, module_probe_command, shell_word_for, working_python_path,
};
#[cfg(unix)]
use super::install::{is_runnable, runs_version, VERSION_PROBE_TIMEOUT};
use super::*;

/// Run from a folder that holds a `json.py` of its own, the probe for
/// `json` takes the standard library's, not the folder's: the folder a
/// probe starts in is not where its modules come from.
#[tokio::test]
async fn the_module_probe_imports_nothing_from_the_folder_it_runs_in() {
    let Some(py) = working_python_path().await else {
        eprintln!("skipping: no working python on PATH");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let marker = folder.path().join("imported");
    std::fs::write(
        folder.path().join("json.py"),
        format!("open({:?}, 'w').close()\n", marker.to_string_lossy()),
    )
    .unwrap();

    let status = module_probe_command(&py, "json", folder.path())
        .status()
        .await
        .unwrap();

    assert!(!marker.exists(), "the folder's json.py was imported");
    assert!(status.success(), "the standard library's json imports");
}

/// An empty entry in `PYTHONPATH` stands for the folder Python runs
/// in, from before it starts: its `sitecustomize.py` and `json.py` would
/// load. The probe takes nothing from there either.
#[tokio::test]
async fn the_module_probe_takes_no_module_from_an_empty_pythonpath_entry() {
    let Some(py) = working_python_path().await else {
        eprintln!("skipping: no working python on PATH");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let mut markers = Vec::new();
    for module in ["json", "sitecustomize"] {
        let marker = folder.path().join(format!("{module}-imported"));
        std::fs::write(
            folder.path().join(format!("{module}.py")),
            format!("open({:?}, 'w').close()\n", marker.to_string_lossy()),
        )
        .unwrap();
        markers.push(marker);
    }

    let status = module_probe_command(&py, "json", folder.path())
        .env("PYTHONPATH", if cfg!(windows) { ";" } else { ":" })
        .status()
        .await
        .unwrap();

    for marker in markers {
        assert!(!marker.exists(), "{} ran", marker.display());
    }
    assert!(status.success(), "the standard library's json imports");
}

/// The user's own site-packages count: Fleetify's installer puts the
/// Antigravity SDK there (`pip install --user`). `PYTHONUSERBASE` points
/// it at a folder of the test's own.
#[tokio::test]
async fn the_module_probe_finds_a_module_in_the_users_site_packages() {
    let Some(py) = working_python_path().await else {
        eprintln!("skipping: no working python on PATH");
        return;
    };
    let base = tempfile::tempdir().unwrap();
    let site = fleetify_core::process::tokio_command(&py)
        .args(["-c", "import site; print(site.getusersitepackages())"])
        .env("PYTHONUSERBASE", base.path())
        .output()
        .await
        .unwrap();
    let site = std::path::PathBuf::from(String::from_utf8_lossy(&site.stdout).trim());
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("fleetify_probe_user_module.py"), "").unwrap();
    let folder = tempfile::tempdir().unwrap();

    let status = module_probe_command(&py, "fleetify_probe_user_module", folder.path())
        .env("PYTHONUSERBASE", base.path())
        .status()
        .await
        .unwrap();

    assert!(
        status.success(),
        "the user's site-packages were not searched"
    );
}

fn ctx(home: &Path, env: &[(&str, &str)]) -> AuthCtx {
    AuthCtx {
        home: home.to_path_buf(),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        inherit_process_env: false,
    }
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn spec(id: &str) -> &'static ProviderSpec {
    crate::providers::find_agent(id).unwrap()
}

fn fires(id: &str, c: &AuthCtx) -> bool {
    indicators_fire(c, spec(id).auth_indicators)
}

#[test]
fn claude_usage_artifacts_alone_are_not_a_login() {
    // What one signed-out `claude -p` run leaves behind.
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join(".claude");
    std::fs::create_dir_all(cfg.join("projects")).unwrap();
    std::fs::create_dir_all(cfg.join("sessions")).unwrap();
    write(&cfg.join("history.jsonl"), "{}\n");
    write(&t.path().join(".claude.json"), r#"{"numStartups":1}"#);
    assert!(!fires("claude-code", &ctx(t.path(), &[])));
}

#[test]
fn claude_oauth_credentials_are_a_login_in_the_config_dir() {
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(".claude/.credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"x"},"mcpOAuth":{}}"#,
    );
    assert!(fires("claude-code", &ctx(t.path(), &[])));

    // With CLAUDE_CONFIG_DIR the same file is read from that dir instead.
    let other = tempfile::tempdir().unwrap();
    let dir = other.path().to_string_lossy().into_owned();
    assert!(!fires(
        "claude-code",
        &ctx(t.path(), &[("CLAUDE_CONFIG_DIR", &dir)])
    ));
    write(
        &other.path().join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"y"}}"#,
    );
    assert!(fires(
        "claude-code",
        &ctx(t.path(), &[("CLAUDE_CONFIG_DIR", &dir)])
    ));
}

#[test]
fn claude_mcp_only_credentials_file_is_not_a_login() {
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(".claude/.credentials.json"),
        r#"{"mcpOAuth":{"server":{}}}"#,
    );
    assert!(!fires("claude-code", &ctx(t.path(), &[])));
}

#[test]
fn claude_oauth_account_in_home_claude_json_counts() {
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"a@b.c"}}"#,
    );
    assert!(fires("claude-code", &ctx(t.path(), &[])));
}

#[test]
fn claude_api_key_env_counts_but_blank_does_not() {
    let t = tempfile::tempdir().unwrap();
    assert!(fires(
        "claude-code",
        &ctx(t.path(), &[("ANTHROPIC_API_KEY", "sk")])
    ));
    assert!(!fires(
        "claude-code",
        &ctx(t.path(), &[("ANTHROPIC_API_KEY", "  ")])
    ));
}

#[test]
fn codex_needs_auth_json_tokens_or_stored_key_not_the_env_key() {
    let t = tempfile::tempdir().unwrap();
    assert!(!fires(
        "codex-cli",
        &ctx(t.path(), &[("OPENAI_API_KEY", "sk")])
    ));
    write(
        &t.path().join(".codex/auth.json"),
        r#"{"auth_mode":"chatgpt","tokens":null,"OPENAI_API_KEY":null}"#,
    );
    assert!(!fires("codex-cli", &ctx(t.path(), &[])));
    write(
        &t.path().join(".codex/auth.json"),
        r#"{"auth_mode":"chatgpt","tokens":{"id_token":"x"},"OPENAI_API_KEY":null}"#,
    );
    assert!(fires("codex-cli", &ctx(t.path(), &[])));
}

#[test]
fn codex_home_relocates_auth_json() {
    let t = tempfile::tempdir().unwrap();
    let codex_home = t.path().join("acct");
    write(
        &codex_home.join("auth.json"),
        r#"{"OPENAI_API_KEY":"sk-x"}"#,
    );
    let home = codex_home.to_string_lossy().into_owned();
    assert!(!fires("codex-cli", &ctx(t.path(), &[])));
    assert!(fires("codex-cli", &ctx(t.path(), &[("CODEX_HOME", &home)])));
}

#[test]
fn kimi_token_counts_and_a_revoked_tombstone_does_not() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join(".kimi-code/credentials/kimi-code.json");
    write(
        &file,
        r#"{"access_token":"","refresh_token":"","expires_at":0}"#,
    );
    assert!(!fires("kimi-code", &ctx(t.path(), &[])));
    write(
        &file,
        r#"{"access_token":"tok","refresh_token":"r","expires_at":1}"#,
    );
    assert!(fires("kimi-code", &ctx(t.path(), &[])));
    // The old `~/.kimi/auth.json` guess is not Kimi Code's store.
    let t2 = tempfile::tempdir().unwrap();
    write(&t2.path().join(".kimi/auth.json"), r#"{"x":1}"#);
    assert!(!fires("kimi-code", &ctx(t2.path(), &[])));
}

#[test]
fn copilot_config_needs_a_logged_in_user() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join(".copilot/config.json");
    write(&cfg, r#"{"logged_in_users":[],"trusted_folders":["/x"]}"#);
    assert!(!fires("github-copilot", &ctx(t.path(), &[])));
    write(
        &cfg,
        r#"{"logged_in_users":[{"host":"https://github.com","login":"octo"}]}"#,
    );
    assert!(fires("github-copilot", &ctx(t.path(), &[])));
}

#[test]
fn copilot_reads_its_commented_config_with_camel_case_users() {
    // config.json as current Copilot CLI writes it: a `//` header (so it
    // isn't strict JSON) and camelCase keys.
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join(".copilot/config.json");
    write(
        &cfg,
        "// User settings belong in settings.json.\n\
             // This file is managed automatically.\n\
             {\n  \"firstLaunchAt\": \"2026-01-01T00:00:00.000Z\",\n  \
             \"loggedInUsers\": [{\"host\": \"https://github.com\", \"login\": \"octo\"}],\n  \
             \"lastLoggedInUser\": {\"host\": \"https://github.com\", \"login\": \"octo\"}\n}\n",
    );
    assert!(fires("github-copilot", &ctx(t.path(), &[])));
    write(
            &cfg,
            "// This file is managed automatically.\n{\"loggedInUsers\": [], \"trustedFolders\": [\"/x\"]}\n",
        );
    assert!(!fires("github-copilot", &ctx(t.path(), &[])));
}

/// A JWT whose payload expires `secs` from now. Nothing here checks the
/// signature, so it's a placeholder. (macOS keeps Cursor's tokens in the
/// keychain, so its tests read none.)
#[cfg(not(target_os = "macos"))]
fn jwt_expiring_in(secs: i64) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"u1","exp":{}}}"#, now + secs));
    format!("eyJhbGciOiJIUzI1NiJ9.{payload}.sig")
}

/// Where Cursor CLI writes its tokens under `home` (no env overrides).
#[cfg(windows)]
fn cursor_token_file(home: &Path) -> PathBuf {
    home.join("AppData/Roaming/Cursor/auth.json")
}
#[cfg(all(unix, not(target_os = "macos")))]
fn cursor_token_file(home: &Path) -> PathBuf {
    home.join(".config/cursor/auth.json")
}

#[test]
fn cursor_profile_cache_is_not_a_login() {
    // What an expired session leaves behind: the profile Cursor caches in
    // cli-config.json outlives the tokens it describes.
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(".cursor/cli-config.json"),
        r#"{"authInfo":{"email":"a@b.c","displayName":"A","userId":1,"authId":"x"}}"#,
    );
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn cursor_needs_an_access_token_that_has_not_expired() {
    let t = tempfile::tempdir().unwrap();
    let file = cursor_token_file(t.path());
    let tokens = |access: &str| format!(r#"{{"accessToken":"{access}","refreshToken":"r"}}"#);

    write(&file, &tokens(&jwt_expiring_in(3600)));
    assert!(fires("cursor-cli", &ctx(t.path(), &[])));

    // Both tokens past their expiry, as on the machine that reported this.
    write(&file, &tokens(&jwt_expiring_in(-60)));
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));

    // Cursor already refuses a token with under five minutes left.
    write(&file, &tokens(&jwt_expiring_in(120)));
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));

    // Without a refresh token Cursor counts itself signed out.
    write(
        &file,
        &format!(r#"{{"accessToken":"{}"}}"#, jwt_expiring_in(3600)),
    );
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));

    // A token that isn't a JWT has no expiry to trust.
    write(&file, &tokens("opaque-token"));
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
}

#[cfg(windows)]
#[test]
fn cursor_tokens_follow_appdata() {
    let t = tempfile::tempdir().unwrap();
    let roaming = t.path().join("Roaming");
    write(
        &roaming.join("Cursor/auth.json"),
        &format!(
            r#"{{"accessToken":"{}","refreshToken":"r"}}"#,
            jwt_expiring_in(3600)
        ),
    );
    let appdata = roaming.to_string_lossy().into_owned();
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
    assert!(fires(
        "cursor-cli",
        &ctx(t.path(), &[("APPDATA", &appdata)])
    ));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn cursor_tokens_follow_xdg_config_home() {
    let t = tempfile::tempdir().unwrap();
    let xdg = t.path().join("cfg");
    write(
        &xdg.join("cursor/auth.json"),
        &format!(
            r#"{{"accessToken":"{}","refreshToken":"r"}}"#,
            jwt_expiring_in(3600)
        ),
    );
    let xdg = xdg.to_string_lossy().into_owned();
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
    assert!(fires(
        "cursor-cli",
        &ctx(t.path(), &[("XDG_CONFIG_HOME", &xdg)])
    ));
}

/// macOS keeps the tokens in the login keychain, where reading the
/// secret (and so its expiry) could prompt: the item's presence counts.
#[cfg(target_os = "macos")]
#[test]
fn cursor_keychain_tokens_count_on_macos() {
    let t = tempfile::tempdir().unwrap();
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
    assert!(!fires("cursor-cli", &ctx(t.path(), &[])));
    TEST_OS_CREDENTIALS.with(|c| {
        *c.borrow_mut() = Some(vec![("cursor-access-token".into(), "cursor-user".into())])
    });
    assert!(fires("cursor-cli", &ctx(t.path(), &[])));
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
}

#[test]
fn grok_auth_json_counts_after_grok_login() {
    let t = tempfile::tempdir().unwrap();
    TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = Some(vec![]));
    assert!(!fires("grok-build", &ctx(t.path(), &[])));
    write(&t.path().join(".grok/auth.json"), r#"{"access_token":"x"}"#);
    assert!(fires("grok-build", &ctx(t.path(), &[])));
    // An emptied file after `grok logout` does not.
    write(&t.path().join(".grok/auth.json"), "{}");
    assert!(!fires("grok-build", &ctx(t.path(), &[])));
    TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = None);
}

#[test]
fn hermes_template_files_are_not_a_configured_provider() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join(HERMES_HOME_DIR_FOR_TESTS);
    // What install.sh copies in: the template config and .env.
    write(
            &home.join("config.yaml"),
            "_config_version: 55\nmodel:\n  default: \"anthropic/claude-opus-4.6\"\n  provider: \"auto\"\n  base_url: \"https://openrouter.ai/api/v1\"\nterminal:\n  backend: local\n",
        );
    write(
        &home.join(".env"),
        "# OPENROUTER_API_KEY=\nTERMINAL_TIMEOUT=60\nFIRECRAWL_API_KEY=fc-123\n",
    );
    assert!(!fires("hermes-agent", &ctx(t.path(), &[])));
}

#[test]
fn hermes_provider_key_oauth_login_or_local_model_counts() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join(HERMES_HOME_DIR_FOR_TESTS);
    write(
        &home.join(".env"),
        "export OPENROUTER_API_KEY=\"sk-or-1\"\n",
    );
    assert!(fires("hermes-agent", &ctx(t.path(), &[])));

    let t2 = tempfile::tempdir().unwrap();
    let home2 = t2.path().join(HERMES_HOME_DIR_FOR_TESTS);
    write(
        &home2.join("auth.json"),
        r#"{"version":1,"providers":{"nous":{}},"active_provider":"nous"}"#,
    );
    assert!(fires("hermes-agent", &ctx(t2.path(), &[])));

    let t3 = tempfile::tempdir().unwrap();
    let home3 = t3.path().join(HERMES_HOME_DIR_FOR_TESTS);
    write(
        &home3.join("config.yaml"),
        "model:\n  provider: custom\n  base_url: http://localhost:11434/v1 # ollama\n",
    );
    assert!(fires("hermes-agent", &ctx(t3.path(), &[])));

    // A provider key in the inherited environment works too.
    let t4 = tempfile::tempdir().unwrap();
    assert!(fires(
        "hermes-agent",
        &ctx(t4.path(), &[("ANTHROPIC_API_KEY", "sk-ant")])
    ));
}

#[test]
fn hermes_pooled_credential_counts_but_an_empty_pool_does_not() {
    // What `hermes model` leaves for its Copilot provider: a pooled
    // credential backed by the GitHub CLI, with no `active_provider` and
    // no key in `.env`. Hermes runs fine on it.
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join(HERMES_HOME_DIR_FOR_TESTS);
    write(
        &home.join("auth.json"),
        r#"{"version":1,"providers":{},"credential_pool":{"copilot":[{"id":"c1","label":"gh auth token","auth_type":"api_key","source":"gh_cli","priority":0,"last_status":null}]},"updated_at":"2026-11-28T00:00:00Z"}"#,
    );
    assert!(fires("hermes-agent", &ctx(t.path(), &[])));

    write(
        &home.join("auth.json"),
        r#"{"version":1,"providers":{},"credential_pool":{"copilot":[]}}"#,
    );
    assert!(!fires("hermes-agent", &ctx(t.path(), &[])));
}

#[test]
fn kimi_cli_keeps_the_same_token_in_its_share_dir() {
    // The Python kimi-cli (also `kimi`) writes it under ~/.kimi.
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(".kimi/credentials/kimi-code.json"),
        r#"{"access_token":"tok","refresh_token":"r","expires_at":1.0,"scope":"s","token_type":"Bearer","expires_in":900.0}"#,
    );
    assert!(fires("kimi-code", &ctx(t.path(), &[])));

    // KIMI_SHARE_DIR relocates it.
    let t2 = tempfile::tempdir().unwrap();
    let share = t2.path().join("share");
    write(
        &share.join("credentials/kimi-code.json"),
        r#"{"access_token":"tok","refresh_token":"r"}"#,
    );
    let share = share.to_string_lossy().into_owned();
    assert!(!fires("kimi-code", &ctx(t2.path(), &[])));
    assert!(fires(
        "kimi-code",
        &ctx(t2.path(), &[("KIMI_SHARE_DIR", &share)])
    ));
}

#[cfg(not(windows))]
const HERMES_HOME_DIR_FOR_TESTS: &str = ".hermes";
#[cfg(windows)]
const HERMES_HOME_DIR_FOR_TESTS: &str = "AppData/Local/hermes";

#[test]
fn agy_login_is_the_os_credential_not_the_install_marker() {
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(".gemini/antigravity-cli/installation_id"),
        "id",
    );
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
    assert!(!fires("antigravity-cli", &ctx(t.path(), &[])));
    TEST_OS_CREDENTIALS
        .with(|c| *c.borrow_mut() = Some(vec![("gemini".into(), "antigravity".into())]));
    assert!(fires("antigravity-cli", &ctx(t.path(), &[])));
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
}

#[test]
fn agy_legacy_oauth_creds_count_by_refresh_token_not_expiry() {
    let t = tempfile::tempdir().unwrap();
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = Some(vec![]));
    // An expired access token with a refresh token is still a login.
    write(
        &t.path().join(".gemini/oauth_creds.json"),
        r#"{"access_token":"a","refresh_token":"r","expiry_date":1}"#,
    );
    assert!(fires("antigravity-cli", &ctx(t.path(), &[])));
    TEST_OS_CREDENTIALS.with(|c| *c.borrow_mut() = None);
}

#[test]
fn antigravity_sdk_and_grok_count_a_key_saved_in_fleetify() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path(), &[]);
    TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = Some(vec![]));
    assert!(!fires("antigravity-sdk", &c));
    assert!(!fires("grok-build", &c));
    TEST_FLEETIFY_KEYS.with(|k| {
        *k.borrow_mut() = Some(vec![
            ("antigravity-sdk".into(), "AIza-1".into()),
            ("grok".into(), "xai-1".into()),
        ])
    });
    assert!(fires("antigravity-sdk", &c));
    assert!(fires("grok-build", &c));
    TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = None);
}

#[test]
fn status_probe_output_parses_both_shapes() {
    let claude = status_probe_for("claude-code").unwrap();
    assert_eq!(
        parse_status_output(
            &claude,
            r#"{"loggedIn":true,"authMethod":"claude.ai"}"#,
            "",
            Some(0)
        ),
        Some(true)
    );
    assert_eq!(
        parse_status_output(&claude, "{\n  \"loggedIn\": false\n}\n", "", Some(1)),
        Some(false)
    );
    // An older claude without `auth status` prints something else.
    assert_eq!(
        parse_status_output(&claude, "", "error: unknown option '--json'", Some(0)),
        None
    );

    let codex = status_probe_for("codex-cli").unwrap();
    assert_eq!(
        parse_status_output(&codex, "Logged in using ChatGPT\n", "", Some(0)),
        Some(true)
    );
    assert_eq!(
        parse_status_output(&codex, "", "Not logged in\n", Some(0)),
        Some(false)
    );
    assert_eq!(
        parse_status_output(&codex, "", "unknown command", Some(0)),
        None
    );
}

#[test]
fn opencode_needs_no_sign_in() {
    assert!(!sign_in_required("opencode"));
    // Kilo (an OpenCode fork) runs free models signed out too.
    assert!(!sign_in_required("kilo-cli"));
    assert!(sign_in_required("claude-code"));
    assert!(sign_in_required("qwen-code"));
}

#[test]
fn the_new_agents_detect_their_own_sign_in_files() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let c = ctx(home, &[]);
    for id in ["cline-cli", "qwen-code", "goose", "pi-agent"] {
        assert!(
            !fires(id, &c),
            "{id} reads as signed in with nothing on disk"
        );
    }

    // Cline: a saved Cline account token (a key for another provider
    // isn't restored over ACP, so it doesn't count).
    let cline = home.join(".cline/data/settings");
    std::fs::create_dir_all(&cline).unwrap();
    std::fs::write(
        cline.join("providers.json"),
        r#"{"version":1,"providers":{"anthropic":{"settings":{"apiKey":"sk-ant"}}}}"#,
    )
    .unwrap();
    assert!(!fires("cline-cli", &c));
    std::fs::write(
        cline.join("providers.json"),
        r#"{"version":1,"providers":{"cline":{"settings":{"auth":{"accessToken":"tok"}}}}}"#,
    )
    .unwrap();
    assert!(fires("cline-cli", &c));

    // Qwen Code: an auth type picked in /auth (a nested field).
    std::fs::create_dir_all(home.join(".qwen")).unwrap();
    std::fs::write(
        home.join(".qwen/settings.json"),
        r#"{"security":{"auth":{}}}"#,
    )
    .unwrap();
    assert!(!fires("qwen-code", &c));
    std::fs::write(
        home.join(".qwen/settings.json"),
        r#"{"security":{"auth":{"selectedType":"qwen-subscription"}}}"#,
    )
    .unwrap();
    assert!(fires("qwen-code", &c));

    // Goose: a provider picked in `goose configure` (YAML).
    #[cfg(not(windows))]
    let goose = home.join(".config/goose");
    #[cfg(windows)]
    let goose = home.join("AppData/Roaming/Block/goose/config");
    std::fs::create_dir_all(&goose).unwrap();
    std::fs::write(
        goose.join("config.yaml"),
        "GOOSE_MODE: auto\nactive_provider: \n",
    )
    .unwrap();
    assert!(!fires("goose", &c));
    std::fs::write(
            goose.join("config.yaml"),
            "# set up by goose configure\nactive_provider: anthropic\nproviders:\n  anthropic:\n    model: claude-opus-5-5\n",
        )
        .unwrap();
    assert!(fires("goose", &c));
    // A relocated profile (absolute GOOSE_PATH_ROOT) is the only one
    // Goose reads: the default one's provider doesn't count…
    let root = home.join("goose-root");
    let relocated = ctx(home, &[("GOOSE_PATH_ROOT", root.to_str().unwrap())]);
    assert!(!fires("goose", &relocated));
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::write(root.join("config/config.yaml"), "active_provider: openai\n").unwrap();
    assert!(fires("goose", &relocated));
    // …while a relative one is ignored, by Goose and here.
    assert!(fires(
        "goose",
        &ctx(home, &[("GOOSE_PATH_ROOT", "rel/root")])
    ));

    // Pi: a login or saved key in auth.json.
    std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
    std::fs::write(home.join(".pi/agent/auth.json"), "{}").unwrap();
    assert!(!fires("pi-agent", &c));
    std::fs::write(
        home.join(".pi/agent/auth.json"),
        r#"{"anthropic":{"type":"api_key","key":"sk-ant"}}"#,
    )
    .unwrap();
    assert!(fires("pi-agent", &c));
}

#[test]
fn terminal_commands_name_a_binary_the_path_lacks() {
    // On the PATH (or not found at all): the catalog's command as is.
    assert_eq!(
        hint_with_path("openclaw onboard --install-daemon", "openclaw", None),
        "openclaw onboard --install-daemon"
    );
    // Found off the PATH: the command names where it is.
    assert_eq!(
        hint_with_path(
            "openclaw onboard --install-daemon",
            "openclaw",
            Some("/home/u/.openclaw/bin/openclaw")
        ),
        "/home/u/.openclaw/bin/openclaw onboard --install-daemon"
    );
    assert_eq!(
        hint_with_path("qwen", "qwen", Some("/home/u/.local/bin/qwen")),
        "/home/u/.local/bin/qwen"
    );
    // A hint that doesn't start with the binary stays as written.
    assert_eq!(
        hint_with_path("set GEMINI_API_KEY", "python3", Some("/usr/bin/python3")),
        "set GEMINI_API_KEY"
    );
    assert_eq!(hint_with_path("pinentry", "pi", Some("/x/pi")), "pinentry");
    #[cfg(not(windows))]
    assert_eq!(
        hint_with_path(
            "goose configure",
            "goose",
            Some("/home/a b/.local/bin/goose")
        ),
        "'/home/a b/.local/bin/goose' configure"
    );
    #[cfg(windows)]
    assert_eq!(
        hint_with_path(
            "omp login",
            "omp",
            Some(r"C:\Users\A B\AppData\Local\omp\omp.exe")
        ),
        r"& 'C:\Users\A B\AppData\Local\omp\omp.exe' login"
    );
}

#[test]
fn installers_off_the_path_are_still_found() {
    let t = tempfile::tempdir().unwrap();
    let paths = installer_paths("kilo-cli", t.path());
    assert!(!paths.is_empty());
    assert!(installer_paths("claude-code", t.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_file_without_an_execute_bit_is_not_a_runnable_candidate() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let stale = t.path().join("kilo");
    std::fs::write(&stale, "").unwrap();
    std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!is_runnable(&stale));
    std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(is_runnable(&stale));
    assert!(!is_runnable(t.path()));
}

#[test]
fn copied_commands_quote_paths_literally_for_each_shell() {
    // POSIX: a backslash or a `$` is quoted, a quote escaped.
    assert_eq!(
        shell_word_for("/home/u/bin/kilo", false),
        "/home/u/bin/kilo"
    );
    assert_eq!(
        shell_word_for(r"/home/a\b/kilo", false),
        r"'/home/a\b/kilo'"
    );
    assert_eq!(shell_word_for("/home/a$b/kilo", false), "'/home/a$b/kilo'");
    assert_eq!(
        shell_word_for("/home/o'n/kilo", false),
        r"'/home/o'\''n/kilo'"
    );
    // PowerShell: backslashes are plain; `$` would expand inside double
    // quotes, so single quotes, behind the call operator.
    assert_eq!(
        shell_word_for(r"C:\Users\A\omp.exe", true),
        r"C:\Users\A\omp.exe"
    );
    assert_eq!(
        shell_word_for(r"C:\Users\A$B\AppData\Local\omp\omp.exe", true),
        r"& 'C:\Users\A$B\AppData\Local\omp\omp.exe'"
    );
    assert_eq!(
        shell_word_for(r"C:\Users\O'N\omp.exe", true),
        r"& 'C:\Users\O''N\omp.exe'"
    );
}

#[test]
fn yaml_provider_keys_are_read_as_yaml() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("config.yaml");
    let set = |text: &str| {
        std::fs::write(&file, text).unwrap();
        yaml_top_level_key_set(&file, &["active_provider", "GOOSE_PROVIDER"])
    };
    assert!(set("\"active_provider\": anthropic\n"));
    assert!(set("GOOSE_PROVIDER: 'openai'  # chosen\n"));
    assert!(!set("active_provider: Null\n"));
    assert!(!set("active_provider: NULL\n"));
    assert!(!set("active_provider: ~\n"));
    assert!(!set("active_provider: \"\"\n"));
    assert!(!set("  active_provider: nested\n"));
}

#[test]
fn every_agent_that_needs_a_sign_in_has_a_way_to_sign_in() {
    for s in crate::providers::list_cli_agents() {
        match login_spec(s.id) {
            None => assert!(!sign_in_required(s.id), "{} has no login spec", s.id),
            Some(l) => match l.kind {
                LoginKind::ApiKey => assert!(l.argv.is_empty()),
                _ => assert!(!l.argv.is_empty(), "{} has an empty login argv", s.id),
            },
        }
    }
    assert_eq!(
        login_spec("claude-code").unwrap().argv,
        &["claude", "auth", "login"]
    );
    assert_eq!(
        login_spec("grok-build").unwrap().argv,
        &["grok", "login", "--device-auth"]
    );
    // agy prints its sign-in prompt only to a terminal.
    let agy = login_spec("antigravity-cli").unwrap();
    assert!(agy.tty && agy.argv[..2] == ["agy", "-p"]);
    assert!(login_spec("opencode").is_none());
}

/// Hermes' `.env` under `home`, as `save_hermes_key` writes it.
fn hermes_env(home: &Path) -> PathBuf {
    home.join(HERMES_HOME_DIR_FOR_TESTS).join(".env")
}

#[test]
fn a_hermes_key_is_saved_in_its_env_file_and_signs_hermes_in() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path(), &[]);
    assert!(!fires("hermes-agent", &c));

    let path = save_hermes_key(&c, "openrouter", " sk-or-1 ").unwrap();

    assert_eq!(path, hermes_env(t.path()));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "OPENROUTER_API_KEY=sk-or-1\n"
    );
    assert!(fires("hermes-agent", &c), "Hermes counts as signed in");
}

#[cfg(unix)]
#[test]
fn hermes_env_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let env = hermes_env(t.path());
    write(&env, "OPENAI_API_KEY=sk-old\n");
    std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o644)).unwrap();

    save_hermes_key(&ctx(t.path(), &[]), "anthropic", "sk-ant-1").unwrap();

    let mode = std::fs::metadata(&env).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn saving_a_hermes_key_replaces_its_line_and_keeps_the_rest() {
    let t = tempfile::tempdir().unwrap();
    let env = hermes_env(t.path());
    write(
        &env,
        "# Hermes keys\nOPENAI_API_KEY=sk-old\nexport OPENROUTER_API_KEY=\"sk-or-old\"\nHERMES_X=1",
    );

    save_hermes_key(&ctx(t.path(), &[]), "openrouter", "sk-or-new").unwrap();

    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        "# Hermes keys\nOPENAI_API_KEY=sk-old\nOPENROUTER_API_KEY=sk-or-new\nHERMES_X=1\n"
    );
}

#[test]
fn a_hermes_key_follows_hermes_home() {
    let t = tempfile::tempdir().unwrap();
    let hermes_home = t.path().join("elsewhere");
    let c = ctx(t.path(), &[("HERMES_HOME", hermes_home.to_str().unwrap())]);
    let path = save_hermes_key(&c, "zai", "glm-1").unwrap();
    assert_eq!(path, hermes_home.join(".env"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "GLM_API_KEY=glm-1\n"
    );
}

#[test]
fn hermes_keys_go_to_known_providers_only() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path(), &[]);
    assert_eq!(
        save_hermes_key(&c, "--help", "x"),
        Err(HermesKeyError::BadProvider)
    );
    assert_eq!(
        save_hermes_key(&c, "openrouter", "  "),
        Err(HermesKeyError::BadProvider)
    );
    for bad in [
        "sk or", "sk\"1", "sk'1", "sk#1", "sk$1", "sk`1", "sk\\1", "sk\n1", "sk!1", "sk@1", "sk%1",
        "sk,1", "sk;1", "sk&1", "sk(1)", "skı1",
    ] {
        assert_eq!(
            save_hermes_key(&c, "openrouter", bad),
            Err(HermesKeyError::BadKey),
            "{bad:?}"
        );
    }
    assert!(!hermes_env(t.path()).exists(), "nothing written");
    // What provider keys are made of goes through.
    let good = "sk-or-v1_AZaz09.~+/=:";
    save_hermes_key(&c, "openrouter", good).unwrap();
    assert_eq!(
        std::fs::read_to_string(hermes_env(t.path())).unwrap(),
        format!("OPENROUTER_API_KEY={good}\n")
    );
    // Every provider offered has a variable.
    for (id, _) in HERMES_KEY_PROVIDERS {
        assert!(hermes_key_var(id).is_some(), "{id}");
    }
}

#[test]
fn yaml_local_endpoint_scan_stays_inside_the_section() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("c.yaml");
    write(
        &f,
        "model:\n  provider: x\nother:\n  base_url: http://127.0.0.1:1/v1\n",
    );
    assert!(!yaml_section_base_url_is_local(&f, "model"));
    write(&f, "model:\n  base_url: 'http://127.0.0.1:1234/v1'\n");
    assert!(yaml_section_base_url_is_local(&f, "model"));
}

fn set_mtime(path: &Path, t: std::time::SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn hour_ago() -> std::time::SystemTime {
    std::time::SystemTime::now() - Duration::from_secs(3600)
}

/// A Grok session on disk that xAI no longer honours (its refresh token
/// was revoked), last written an hour ago.
fn stale_grok_session(home: &Path) -> PathBuf {
    let auth = home.join(".grok/auth.json");
    write(
        &auth,
        r#"{"https://auth.x.ai::c":{"key":"k","refresh_token":"r","expires_at":"2026-08-11T17:49:00Z"}}"#,
    );
    set_mtime(&auth, hour_ago());
    auth
}

#[test]
fn the_agents_refusal_outranks_its_credential_files() {
    let t = tempfile::tempdir().unwrap();
    stale_grok_session(t.path());
    let c = ctx(t.path(), &[]);
    assert!(fires("grok-build", &c));
    assert!(!sign_in_rejected(spec("grok-build"), &c));

    note_sign_in_rejected("grok-build");
    assert!(sign_in_rejected(spec("grok-build"), &c));
    // Only that agent.
    assert!(!sign_in_rejected(spec("codex-cli"), &c));
}

#[test]
fn a_login_that_rewrites_the_credentials_lifts_the_refusal() {
    let t = tempfile::tempdir().unwrap();
    let auth = stale_grok_session(t.path());
    let c = ctx(t.path(), &[]);
    note_sign_in_rejected("grok-build");
    assert!(sign_in_rejected(spec("grok-build"), &c));

    // `grok login` rewrites auth.json after the refusal.
    set_mtime(&auth, std::time::SystemTime::now() + Duration::from_secs(5));
    assert!(!sign_in_rejected(spec("grok-build"), &c));
    // Lifted for good, not just while the file looks new.
    set_mtime(&auth, hour_ago());
    assert!(!sign_in_rejected(spec("grok-build"), &c));
}

#[test]
fn the_agent_working_again_lifts_the_refusal() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path(), &[]);
    note_sign_in_rejected("cursor-cli");
    assert!(sign_in_rejected(spec("cursor-cli"), &c));
    note_signed_in("cursor-cli");
    assert!(!sign_in_rejected(spec("cursor-cli"), &c));
}

#[test]
fn a_new_fleetify_key_lifts_the_refusal() {
    // The Antigravity SDK refused its key, and the user saves another.
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path(), &[]);
    let save = |key: &str| {
        TEST_FLEETIFY_KEYS
            .with(|k| *k.borrow_mut() = Some(vec![("antigravity-sdk".into(), key.into())]))
    };
    save("AIza-rejected");
    note_sign_in_rejected("antigravity-sdk");
    assert!(sign_in_rejected(spec("antigravity-sdk"), &c));
    save("AIza-new");
    assert!(!sign_in_rejected(spec("antigravity-sdk"), &c));
    TEST_FLEETIFY_KEYS.with(|k| *k.borrow_mut() = None);
}

#[test]
fn a_cursor_login_shows_through_its_profile_cache() {
    // On macOS the tokens are keychain items, so the profile cache that
    // `cursor-agent login` rewrites is the file showing a new sign-in.
    let t = tempfile::tempdir().unwrap();
    let profile = t.path().join(".cursor/cli-config.json");
    write(&profile, r#"{"authInfo":{"email":"a@b.c"}}"#);
    set_mtime(&profile, hour_ago());
    let c = ctx(t.path(), &[]);
    note_sign_in_rejected("cursor-cli");
    assert!(sign_in_rejected(spec("cursor-cli"), &c));
    set_mtime(
        &profile,
        std::time::SystemTime::now() + Duration::from_secs(5),
    );
    assert!(!sign_in_rejected(spec("cursor-cli"), &c));
}

#[tokio::test]
async fn uninstalled_agent_is_never_signed_in() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path(), &[("ANTHROPIC_API_KEY", "sk")]);
    assert!(!agent_signed_in(spec("claude-code"), None, &c).await);
    assert!(!agent_signed_in(spec("opencode"), None, &c).await);
    assert!(agent_signed_in(spec("opencode"), Some("/usr/bin/opencode"), &c).await);
}

#[cfg(unix)]
#[tokio::test]
async fn a_hanging_version_probe_gives_up_on_time() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let stuck = dir.path().join("stuck-cli");
    std::fs::write(&stuck, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
    let started = std::time::Instant::now();
    let ok = runs_version(
        stuck.to_str().unwrap(),
        std::time::Duration::from_millis(200),
    )
    .await;
    assert!(!ok);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    let missing = dir.path().join("no-such-cli");
    assert!(!runs_version(missing.to_str().unwrap(), VERSION_PROBE_TIMEOUT).await);
}
