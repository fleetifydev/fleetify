//! TOML literal emitters for Codex CLI `-c <key>=<value>` args.
//! Mirrors `_toml_quote` / `_toml_inline_table` / `_toml_inline_array`
//! from the Python codex_bridge — keeps the exact same escape rules so
//! that round-tripping registry entries (including headers with quotes
//! or backslashes) match the wire format Codex expects.

pub fn quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

pub fn inline_table<I, K, V>(pairs: I) -> String
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let parts: Vec<String> = pairs
        .into_iter()
        .map(|(k, v)| format!("{} = {}", quote(k.as_ref()), quote(v.as_ref())))
        .collect();
    format!("{{ {} }}", parts.join(", "))
}

pub fn inline_array<I, S>(items: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let parts: Vec<String> = items.into_iter().map(|s| quote(s.as_ref())).collect();
    format!("[{}]", parts.join(", "))
}

/// Codex's home: `CODEX_HOME` when it is set and not empty, else `~/.codex`.
pub fn codex_home() -> std::path::PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|home| !home.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| fleetify_core::user_home().join(".codex"))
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
/// process. Empty when the file is missing or isn't TOML.
pub fn helper_overrides(codex_home: &std::path::Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(codex_home.join("config.toml")) else {
        return Vec::new();
    };
    let Ok(config) = text.parse::<toml::Table>() else {
        return Vec::new();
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
    if let Some(provider) = pick("model_provider").filter(|id| is_override_key(id)) {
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
            match value {
                toml::Value::String(_) | toml::Value::Integer(_) | toml::Value::Boolean(_) => {
                    pairs.push((path, value.clone()));
                }
                // `query_params`, `env_http_headers`: names to strings.
                toml::Value::Table(entries) => {
                    let mut entries: Vec<_> = entries.iter().collect();
                    entries.sort_by(|a, b| a.0.cmp(b.0));
                    for (name, entry) in entries {
                        if is_override_key(name) && entry.is_str() {
                            pairs.push((format!("{path}.{name}"), entry.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    pairs
        .into_iter()
        .flat_map(|(key, value)| ["-c".to_string(), format!("{key}={value}")])
        .collect()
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
query_params = { api-version = "2025-04-01-preview" }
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

        assert_eq!(
            helper_overrides(home.path()),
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
        assert!(helper_overrides(home.path()).is_empty());
        std::fs::write(
            home.path().join("config.toml"),
            "model = \"o3\"\nmodel_provider = \"openai\"\n",
        )
        .unwrap();
        assert_eq!(
            helper_overrides(home.path()),
            ["-c", "model=\"o3\"", "-c", "model_provider=\"openai\""]
        );
        std::fs::write(home.path().join("config.toml"), "model = [").unwrap();
        assert!(helper_overrides(home.path()).is_empty());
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

    #[test]
    fn inline_table_preserves_pair_order_and_escapes() {
        let s = inline_table([("Authorization", "Bearer abc"), ("X-Y", "v")]);
        assert_eq!(s, "{ \"Authorization\" = \"Bearer abc\", \"X-Y\" = \"v\" }");
    }

    #[test]
    fn inline_table_escapes_values_with_quotes() {
        let s = inline_table([("k", "v\"x")]);
        assert_eq!(s, "{ \"k\" = \"v\\\"x\" }");
    }

    #[test]
    fn inline_array_quotes_each_item() {
        let s = inline_array(["a", "b", "c"]);
        assert_eq!(s, "[\"a\", \"b\", \"c\"]");
    }

    #[test]
    fn inline_array_escapes_items() {
        let s = inline_array(["a\\b", "c\"d"]);
        assert_eq!(s, "[\"a\\\\b\", \"c\\\"d\"]");
    }
}
