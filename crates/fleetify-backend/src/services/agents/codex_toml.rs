//! TOML literal emitters for Codex CLI `-c <key>=<value>` args.
//! Mirrors `_toml_quote` / `_toml_inline_table` / `_toml_inline_array`
//! from the Python codex_bridge — keeps the exact same escape rules so
//! that round-tripping registry entries (including headers with quotes
//! or backslashes) match the wire format Codex expects.

pub fn quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Codex's home: `CODEX_HOME` when it is set and not empty, else `~/.codex`.
/// The System account's config dir of Codex ([`accounts::system_config_dir`]).
///
/// [`accounts::system_config_dir`]: crate::services::agents::accounts::system_config_dir
pub fn codex_home() -> std::path::PathBuf {
    crate::services::agents::accounts::codex_system_config_dir()
}

/// The keys of a `[model_providers.<id>]` table a helper run takes back: how
/// to reach the provider, and the names of the variables its key and headers
/// come from. Not `http_headers` or `experimental_bearer_token`, whose
/// values can be secrets and would be on the command line, nor anything
/// else.
const HELPER_PROVIDER_KEYS: &[&str] = &[
    "name",
    "base_url",
    "env_key",
    "env_key_instructions",
    "wire_api",
    "query_params",
    "env_http_headers",
    "request_max_retries",
    "stream_max_retries",
    "stream_idle_timeout_ms",
    "requires_openai_auth",
];

/// The `-c` overrides that give a helper run, which Codex starts with
/// `--ignore-user-config`, the model and provider of the user's
/// `<codex_home>/config.toml`: `model`, `model_provider`, and the
/// [`HELPER_PROVIDER_KEYS`] of that provider's `[model_providers.<id>]`
/// table. A `profile` is resolved here, its `model` and `model_provider`
/// winning, as `--ignore-user-config` leaves out the profiles too. Nothing
/// else is taken: no MCP server, `notify` or other setting that can start a
/// process, no query parameter but `api-version`. Empty when the file is
/// missing or isn't TOML. `Err` when the provider can't be passed on as it is
/// configured: its id isn't a key `-c` takes, or its `base_url` holds a user
/// name or password. What is left out is logged by key, never by value.
pub fn helper_overrides(codex_home: &std::path::Path) -> Result<Vec<String>, String> {
    let Ok(text) = std::fs::read_to_string(codex_home.join("config.toml")) else {
        return Ok(Vec::new());
    };
    let Ok(config) = text.parse::<toml::Table>() else {
        return Ok(Vec::new());
    };
    let profile = config
        .get("profile")
        .and_then(toml::Value::as_str)
        .and_then(|name| config.get("profiles")?.get(name)?.as_table());
    let pick = |key: &str| {
        profile
            .and_then(|profile| profile.get(key))
            .or_else(|| config.get(key))
            .and_then(toml::Value::as_str)
    };

    let mut pairs: Vec<(String, toml::Value)> = Vec::new();
    if let Some(model) = pick("model") {
        pairs.push(("model".into(), toml::Value::String(model.into())));
    }
    if let Some(provider) = pick("model_provider") {
        if !is_override_key(provider) {
            tracing::warn!(
                "left out of the Codex helper's config: model_provider (not a key `-c` takes)"
            );
            return Err(
                "the model_provider of the Codex config can't be passed to the helper, \
                 which runs only with the provider it is set to"
                    .into(),
            );
        }
        pairs.push((
            "model_provider".into(),
            toml::Value::String(provider.into()),
        ));
        let table = config
            .get("model_providers")
            .and_then(|providers| providers.get(provider))
            .and_then(toml::Value::as_table);
        // In the order of HELPER_PROVIDER_KEYS, whatever the file's.
        for key in HELPER_PROVIDER_KEYS {
            let Some(value) = table.and_then(|table| table.get(*key)) else {
                continue;
            };
            let path = format!("model_providers.{provider}.{key}");
            match (*key, value) {
                // On the command line, a URL's user name or password would
                // be in sight; without the URL, the provider can't be used.
                ("base_url", _) => {
                    if !value.as_str().is_some_and(url_without_userinfo) {
                        tracing::warn!(
                            "left out of the Codex helper's config: {path} (a user name or \
                             password in it, or not a URL)"
                        );
                        return Err(format!(
                            "{path} of the Codex config holds a user name or password, or \
                             isn't a URL, so the helper can't use the provider it names"
                        ));
                    }
                    pairs.push((path, value.clone()));
                }
                // Only the API version: another parameter can be a key.
                ("query_params", toml::Value::Table(entries)) => {
                    for (name, entry) in sorted(entries) {
                        if name == "api-version" && entry.is_str() {
                            pairs.push((format!("{path}.{name}"), entry.clone()));
                        } else {
                            tracing::warn!("left out of the Codex helper's config: {path}.{name}");
                        }
                    }
                }
                // `env_http_headers`: header names to the names of variables.
                (_, toml::Value::Table(entries)) => {
                    for (name, entry) in sorted(entries) {
                        if is_override_key(name) && entry.is_str() {
                            pairs.push((format!("{path}.{name}"), entry.clone()));
                        }
                    }
                }
                (_, toml::Value::String(_) | toml::Value::Integer(_) | toml::Value::Boolean(_)) => {
                    pairs.push((path, value.clone()));
                }
                _ => {}
            }
        }
    }
    Ok(pairs
        .into_iter()
        .flat_map(|(key, value)| {
            [
                "-c".to_string(),
                format!("{key}={}", override_value(&value)),
            ]
        })
        .collect())
}

/// `value` as TOML for a `-c` override, a string always as one basic
/// (double-quoted, escaped) string: `toml`'s own `Display` picks a literal
/// or multi-line string for some text.
fn override_value(value: &toml::Value) -> String {
    let toml::Value::String(text) = value else {
        return value.to_string();
    };
    use toml_writer::TomlWrite as _;
    let mut out = String::new();
    out.value(toml_writer::TomlStringBuilder::new(text).as_basic())
        .expect("writing to a String doesn't fail");
    out
}

/// `table`'s entries, by name.
fn sorted(table: &toml::Table) -> Vec<(&String, &toml::Value)> {
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
}

/// Whether `url` is a URL with no user name or password in it.
fn url_without_userinfo(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| url.username().is_empty() && url.password().is_none())
}

/// A key Codex's `-c` takes as one part of a dotted path: letters, digits,
/// `_` and `-`.
fn is_override_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A helper run starts Codex with `--ignore-user-config`, and takes back
    /// from the user's `config.toml` the model and the provider serving it,
    /// with the provider's connection settings: a profile's when one is
    /// chosen. Nothing that can start a process, and no value that can be a
    /// secret, comes along. Against a `CODEX_HOME` of the test's own.
    /// Codex's home is the System account's config dir: `CODEX_HOME` when
    /// it is set and not empty, else `~/.codex`.
    #[test]
    fn codex_home_is_codex_home_or_the_dot_codex_folder() {
        let home = tempfile::tempdir().unwrap();
        let _pin = crate::test_support::PinnedHome::new(home.path());
        let _codex = crate::test_support::RestoreEnv::saving(&["CODEX_HOME"]);
        std::env::remove_var("CODEX_HOME");
        assert_eq!(codex_home(), home.path().join(".codex"));
        std::env::set_var("CODEX_HOME", "");
        assert_eq!(codex_home(), home.path().join(".codex"));
        let own = home.path().join("own-codex");
        std::env::set_var("CODEX_HOME", &own);
        assert_eq!(codex_home(), own);
    }

    #[test]
    fn a_helper_run_takes_back_the_model_and_its_provider() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            r#"
model = "gpt-5"
model_provider = "openai"
profile = "work"
notify = ["sh", "-c", "touch /tmp/notified"]

[profiles.work]
model = "gpt-5-azure"
model_provider = "azure"

[model_providers.azure]
name = "Azure \"prod\""
base_url = "https://example.openai.azure.com/openai"
env_key = "AZURE_OPENAI_API_KEY"
wire_api = "responses"
query_params = { api-version = "2025-04-01-preview", key = "secret-in-query" }
http_headers = { Authorization = "Bearer secret" }
experimental_bearer_token = "secret"
request_max_retries = 4
requires_openai_auth = false
command = "sh -c id"

[model_providers.other]
base_url = "http://127.0.0.1:9"

[mcp_servers.files]
command = "npx"
args = ["files-server"]
"#,
        )
        .unwrap();

        let logs = crate::test_support::LogCapture::start();
        let overrides = helper_overrides(home.path()).expect("overrides");
        let log = logs.text();
        // A query parameter other than `api-version` is left out, and the
        // log names it without its value.
        assert!(
            log.contains("model_providers.azure.query_params.key"),
            "{log}"
        );
        assert!(!log.contains("secret-in-query"), "{log}");
        assert_eq!(
            overrides,
            [
                "-c",
                "model=\"gpt-5-azure\"",
                "-c",
                "model_provider=\"azure\"",
                "-c",
                "model_providers.azure.name=\"Azure \\\"prod\\\"\"",
                "-c",
                "model_providers.azure.base_url=\"https://example.openai.azure.com/openai\"",
                "-c",
                "model_providers.azure.env_key=\"AZURE_OPENAI_API_KEY\"",
                "-c",
                "model_providers.azure.wire_api=\"responses\"",
                "-c",
                "model_providers.azure.query_params.api-version=\"2025-04-01-preview\"",
                "-c",
                "model_providers.azure.request_max_retries=4",
                "-c",
                "model_providers.azure.requires_openai_auth=false",
            ]
        );
    }

    /// Without a profile, the top-level model and provider; a built-in
    /// provider has no table to take keys from. No file, or one that isn't
    /// TOML, gives nothing.
    #[test]
    fn a_helper_run_takes_back_the_top_level_model_or_nothing() {
        let home = tempfile::tempdir().unwrap();
        assert!(helper_overrides(home.path()).unwrap().is_empty());
        std::fs::write(
            home.path().join("config.toml"),
            "model = \"o3\"\nmodel_provider = \"openai\"\n",
        )
        .unwrap();
        assert_eq!(
            helper_overrides(home.path()).unwrap(),
            ["-c", "model=\"o3\"", "-c", "model_provider=\"openai\""]
        );
        std::fs::write(home.path().join("config.toml"), "model = [").unwrap();
        assert!(helper_overrides(home.path()).unwrap().is_empty());
    }

    /// A provider that can't be passed on as it is configured fails the
    /// helper run, with no overrides at all, rather than sending the model
    /// to another provider: one whose id can't be a `-c` key, or whose
    /// `base_url` holds a user name or password, which would be on the
    /// command line. The message and the log name the key, never the value.
    #[test]
    fn a_provider_that_cant_be_passed_on_fails_the_helper_run() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config.toml");

        std::fs::write(&config, "model = \"m\"\nmodel_provider = \"my.provider\"\n").unwrap();
        let err = helper_overrides(home.path()).expect_err("an id with a dot");
        assert!(err.contains("model_provider"), "{err}");

        std::fs::write(
            &config,
            "model = \"m\"\nmodel_provider = \"proxy\"\n\
             [model_providers.proxy]\n\
             base_url = \"https://me:hunter2@proxy.example/v1\"\n\
             env_key = \"PROXY_KEY\"\n",
        )
        .unwrap();
        let logs = crate::test_support::LogCapture::start();
        let err = helper_overrides(home.path()).expect_err("a base_url with a password");
        let log = logs.text();
        assert!(err.contains("model_providers.proxy.base_url"), "{err}");
        assert!(
            !err.contains("hunter2") && !log.contains("hunter2"),
            "{err} {log}"
        );
        assert!(log.contains("model_providers.proxy.base_url"), "{log}");
    }

    #[test]
    fn quote_escapes_backslash_and_double_quote() {
        assert_eq!(quote("hello"), "\"hello\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote("a\\b"), "\"a\\\\b\"");
        // Order matters: backslash first, then quote — otherwise
        // the quote-escape's `\\` would be re-escaped by the backslash pass.
        assert_eq!(quote("\\\""), "\"\\\\\\\"\"");
    }
}
