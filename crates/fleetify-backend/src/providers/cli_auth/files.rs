//! Reading the credential files the indicators point at: JSON, YAML,
//! dotenv and JWT, and the keys saved in Fleetify.

use super::*;

#[cfg(test)]
thread_local! {
    /// Test seam: the `(provider, key)` pairs tests pretend are saved in
    /// Fleetify, so they don't race other tests over the process-wide key
    /// cache.
    pub(super) static TEST_FLEETIFY_KEYS: std::cell::RefCell<Option<Vec<(String, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// The key the user saved for `provider` in Fleetify (the shell pushes the
/// keychain's keys into `providers::keys` after every change).
pub(super) fn fleetify_key(provider: &str) -> Option<String> {
    #[cfg(test)]
    {
        if let Some(found) = TEST_FLEETIFY_KEYS.with(|t| {
            t.borrow().as_ref().map(|v| {
                v.iter()
                    .find(|(p, _)| p == provider)
                    .map(|(_, k)| k.clone())
            })
        }) {
            return found;
        }
    }
    crate::providers::keys::get_key(provider)
}

pub(super) fn fleetify_key_saved(provider: &str) -> bool {
    fleetify_key(provider).is_some_and(|k| !k.trim().is_empty())
}

/// Not null, blank, `false` or `0`. A list or object holds something only
/// when something inside it does, so `{"copilot": []}` (an empty credential
/// pool) and `{"id_token": ""}` hold nothing.
pub(super) fn holds_something(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => a.iter().any(holds_something),
        Value::Object(o) => o.values().any(holds_something),
    }
}

pub(super) fn read_json(path: &Path) -> Option<Value> {
    parse_json_lenient(&std::fs::read_to_string(path).ok()?)
}

/// JSON, or JSON with `//` and `/* */` comments: Copilot's config.json
/// starts with a comment header.
pub(super) fn parse_json_lenient(raw: &str) -> Option<Value> {
    serde_json::from_str(raw)
        .ok()
        .or_else(|| serde_json::from_str(&strip_json_comments(raw)).ok())
}

/// `raw` without its `//` and `/* */` comments. String literals, escapes
/// included, are left as they are.
pub(super) fn strip_json_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                // Up to the end of the line, which stays.
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut prev = '\0';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Seconds since the Unix epoch.
pub(super) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A JWT's `exp` claim, in seconds since the epoch. The signature isn't
/// checked: only the agent's server can do that, and expiry is all we ask.
pub(super) fn jwt_expiry(token: &str) -> Option<i64> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    let exp = claims.get("exp")?;
    exp.as_i64().or_else(|| exp.as_f64().map(|f| f as i64))
}

/// `path` is JSON whose `field` is a JWT still valid for `min_ttl_secs`, and
/// whose `with` fields all hold something.
pub(super) fn jwt_file_valid(path: &Path, field: &str, with: &[&str], min_ttl_secs: u64) -> bool {
    let Some(v) = read_json(path) else {
        return false;
    };
    if !with.iter().all(|f| v.get(*f).is_some_and(holds_something)) {
        return false;
    }
    v.get(field)
        .and_then(Value::as_str)
        .and_then(jwt_expiry)
        .is_some_and(|exp| exp - unix_now() >= min_ttl_secs as i64)
}

/// `path` is JSON whose `field` holds something. A dotted `field` walks
/// nested objects (`security.auth.selectedType`).
pub(super) fn json_field_holds_something(path: &Path, field: &str) -> bool {
    read_json(path)
        .and_then(|v| {
            field
                .split('.')
                .try_fold(v, |node, key| node.get(key).cloned())
        })
        .is_some_and(|f| holds_something(&f))
}

/// The YAML file sets one of the top-level `keys` to a non-empty value. A
/// line scan, not a YAML parse: a key at column 0, its value on the same
/// line (`active_provider: anthropic`), quotes and comments allowed.
pub(super) fn yaml_top_level_key_set(path: &Path, keys: &[&str]) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    raw.lines().any(|line| {
        if line.starts_with(char::is_whitespace) || line.starts_with('#') {
            return false;
        }
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        let unquote = |s: &str| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        let key = unquote(key);
        let value = unquote(value.split(" #").next().unwrap_or(""));
        keys.contains(&key.as_str())
            && !value.is_empty()
            && !value.eq_ignore_ascii_case("null")
            && value != "~"
    })
}

/// `path` holds something: non-empty JSON, or non-blank text.
pub(super) fn file_holds_something(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    match parse_json_lenient(&raw) {
        Some(v) => holds_something(&v),
        None => !raw.trim().is_empty(),
    }
}

/// A dotenv file assigns a non-empty value to one of `names`. Comments,
/// `export ` prefixes and surrounding quotes are understood.
pub(super) fn dotenv_sets_any(path: &Path, names: &[&str]) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    raw.lines().any(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return false;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
        names.contains(&key.trim()) && !value.trim().is_empty()
    })
}

/// The YAML file's top-level `section:` block sets `base_url` to a loopback
/// address. A line scan, not a YAML parse: the block is the run of indented
/// lines after `section:` at column 0.
pub(super) fn yaml_section_base_url_is_local(path: &Path, section: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let header = format!("{section}:");
    let mut in_section = false;
    for line in raw.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if !indented {
            in_section = line.trim_end() == header;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(rest) = line.trim_start().strip_prefix("base_url:") {
            let url = rest
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            return is_loopback_url(url);
        }
    }
    false
}

pub(super) fn is_loopback_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or("");
    let host = rest.split(['/', ':']).next().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]") || host.starts_with("127.")
}

/// The GitHub CLI is signed in to github.com: Copilot's last-resort
/// credential (`gh auth token`). `hosts.yml` lives in `$GH_CONFIG_DIR`, else
/// `$XDG_CONFIG_HOME/gh`, else `~/.config/gh` (`%AppData%\GitHub CLI` on
/// Windows), and lists every host gh holds a login for.
pub(super) fn gh_cli_signed_in(ctx: &AuthCtx) -> bool {
    if which::which("gh").is_err() {
        return false;
    }
    let dir = if let Some(d) = ctx.var("GH_CONFIG_DIR") {
        PathBuf::from(d)
    } else if cfg!(windows) {
        match ctx.var("APPDATA") {
            Some(appdata) => PathBuf::from(appdata).join("GitHub CLI"),
            None => ctx.home.join("AppData/Roaming/GitHub CLI"),
        }
    } else {
        ctx.config_dir("XDG_CONFIG_HOME", "gh", ".config/gh")
    };
    std::fs::read_to_string(dir.join("hosts.yml"))
        .map(|raw| raw.lines().any(|l| l.trim_end() == "github.com:"))
        .unwrap_or(false)
}
