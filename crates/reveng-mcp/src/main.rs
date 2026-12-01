//! `fleet-reveng-mcp` — stdio MCP server with reverse-engineering
//! toolkit. Phase-2 cut: `fetch_url` + `save_asset`. The HTML / JS
//! parsing tools (`discover_assets`, `find_endpoints`) follow.
//!
//! Faithful subset of `services/reveng_mcp.py`.
//!
//! Env:
//!   FLEETIFY_PROJECT_PATH — root dir for save_asset writes
//!   FLEETIFY_SESSION_ID   — informational, not used for routing here

// Agent CLIs start this server with its standard streams piped, and not all of
// them stop Windows from opening a console window for a console program. A
// GUI-subsystem program gets no console, and this one needs none: it uses only
// the standard streams it inherits (Rust reads a missing one as end of input
// and drops what is written to it).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const MAX_BODY: usize = 2_000_000; // 2 MB ceiling on fetched body bytes
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut stdout = tokio::io::stdout();
    let mut line = String::new();
    loop {
        line.clear();
        let n = stdin.read_line(&mut line).await?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(reply) = handle(msg).await {
            let mut buf = serde_json::to_vec(&reply)?;
            buf.push(b'\n');
            stdout.write_all(&buf).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

async fn handle(msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = msg
        .get("params")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "fleet-reveng-mcp", "version": env!("CARGO_PKG_VERSION") }
            }
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0", "id": id,
            "result": { "tools": tools_list() }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(Value::Object(Default::default()));
            let result = match name {
                "fetch_url" => fetch_url(args).await,
                "save_asset" => save_asset(args).await,
                "find_endpoints" => find_endpoints(args),
                "discover_assets" => discover_assets(args).await,
                other => Err(format!("unknown tool: {other}")),
            };
            Some(match result {
                Ok(v) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": v.to_string() }],
                        "isError": false
                    }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": e }],
                        "isError": true
                    }
                }),
            })
        }
        _ => Some(json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": format!("method not handled: {method}") }
        })),
    }
}

fn tools_list() -> Value {
    json!([
        {
            "name": "fetch_url",
            "description": "Fetch a URL with a browser-like User-Agent and return the body (truncated at 2 MB) + status + headers. Use for inspecting web assets during reverse-engineering.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url":     { "type": "string", "description": "Absolute URL to fetch." },
                    "method":  { "type": "string", "enum": ["GET", "POST"], "default": "GET" },
                    "headers": { "type": "object", "description": "Optional request headers (string → string map)." },
                    "body":    { "type": "string", "description": "Optional request body (string)." }
                },
                "required": ["url"]
            }
        },
        {
            "name": "discover_assets",
            "description": "Fetch a URL and extract every asset reference (src=, href=, data-src=, link rel=stylesheet). Returns deduplicated absolute URLs grouped by asset kind (script, stylesheet, image, link, other).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Page URL to fetch + scan." }
                },
                "required": ["url"]
            }
        },
        {
            "name": "find_endpoints",
            "description": "Scan a chunk of HTML / JS source for API endpoint URLs. Matches absolute http(s):// URLs, fetch('/path') / fetch(\"/path\") string literals, and `url:` / `endpoint:` config-style keys. Returns deduplicated entries with the call site's surrounding context (60 chars before + after).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content":  { "type": "string", "description": "Source text to scan (HTML, JS, JSON, …)." },
                    "base_url": { "type": "string", "description": "Optional base URL used to resolve relative paths." },
                    "limit":    { "type": "integer", "minimum": 1, "maximum": 500, "default": 200 }
                },
                "required": ["content"]
            }
        },
        {
            "name": "save_asset",
            "description": "Write a discovered asset to disk under <project>/.fleetify/reveng-assets/. Returns the absolute path.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filename": { "type": "string", "description": "A plain file name: no path separators, ':' or control characters." },
                    "content":  { "type": "string", "description": "File content. Binary callers should base64-encode and set encoding='base64'." },
                    "encoding": { "type": "string", "enum": ["utf-8", "base64"], "default": "utf-8" }
                },
                "required": ["filename", "content"]
            }
        }
    ])
}

/// Where `fetch_url` and `discover_assets` may go. The URLs come from the
/// model, and so from whatever pages it has read, so by default they reach
/// only the public internet: an http or https URL whose host is a public
/// address, or a name that resolves only to public addresses. The check
/// runs on the URL, in the DNS resolver for the addresses the connection
/// then uses, and on every redirect. No proxy is used, as a proxy would
/// resolve and dial the name itself.
///
/// `FLEETIFY_REVENG_ALLOW_LOCAL=1` in the sidecar's environment also
/// allows loopback and private addresses, for a site running on the
/// user's machine or network. Link-local addresses, where cloud metadata
/// services answer, stay refused either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Public,
    Local,
}

/// The variable that allows local targets.
const ALLOW_LOCAL_VAR: &str = "FLEETIFY_REVENG_ALLOW_LOCAL";

impl Reach {
    fn from_env() -> Self {
        Self::from_value(std::env::var(ALLOW_LOCAL_VAR).ok().as_deref())
    }

    /// Local targets only for exactly `1`.
    fn from_value(value: Option<&str>) -> Self {
        if value == Some("1") {
            Reach::Local
        } else {
            Reach::Public
        }
    }

    fn allows(self, ip: std::net::IpAddr) -> bool {
        if fleetify_core::net::is_link_local_or_metadata(ip) {
            return false;
        }
        match self {
            Reach::Public => fleetify_core::net::is_public_ip(ip),
            Reach::Local => true,
        }
    }

    fn refusal(self, what: &str) -> String {
        match self {
            // The setting that allows local targets is the user's, in the
            // docs: the model isn't pointed at it.
            Reach::Public => format!("refused: {what} is not a public address"),
            Reach::Local => format!("refused: {what} is a link-local or metadata address"),
        }
    }
}

/// Names that are local by convention. With [`Reach::Public`] they are
/// refused before any lookup.
const LOCAL_SUFFIXES: &[&str] = &[".localhost", ".local", ".internal", ".lan", ".home.arpa"];

/// Names of cloud metadata services, refused with either [`Reach`].
const METADATA_NAMES: &[&str] = &["metadata.google.internal", "metadata.goog"];

/// Whether a fetch may go to `url`, by its scheme and host. A name is
/// checked again, by its addresses, in [`FenceResolver`].
fn check_url(url: &reqwest::Url, reach: Reach) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "refused: only http and https URLs can be fetched, not {}:",
            url.scheme()
        ));
    }
    let Some(host) = url.host_str() else {
        return Err("refused: the URL has no host".into());
    };
    // The URL parser writes every IPv4 spelling (`127.1`, `2130706433`,
    // `0x7f000001`) as a dotted quad, and an IPv6 address in brackets.
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return if reach.allows(ip) {
            Ok(())
        } else {
            Err(reach.refusal(&ip.to_string()))
        };
    }
    // Without the root dot: `localhost.` is `localhost`.
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if METADATA_NAMES.contains(&name.as_str()) {
        return Err(Reach::Local.refusal(&name));
    }
    let local = name == "localhost"
        || !name.contains('.')
        || LOCAL_SUFFIXES.iter().any(|s| name.ends_with(s));
    if local && reach == Reach::Public {
        return Err(reach.refusal(&name));
    }
    Ok(())
}

/// The resolver's refusal: the name has no address, or one `reach` refuses.
#[derive(Debug, PartialEq, Eq)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// `addrs` unchanged when `reach` allows every one, otherwise refused. All
/// or nothing: a name that answers with a refused address next to allowed
/// ones is pointing somewhere it should not.
fn vet(
    addrs: Vec<std::net::SocketAddr>,
    reach: Reach,
) -> Result<Vec<std::net::SocketAddr>, Refused> {
    match addrs.iter().find(|a| !reach.allows(a.ip())) {
        _ if addrs.is_empty() => Err(Refused("refused: the name has no address".into())),
        Some(bad) => Err(Refused(reach.refusal(&bad.ip().to_string()))),
        None => Ok(addrs),
    }
}

/// The fetch client's DNS resolver. The connector dials exactly the
/// addresses returned here, all vetted by [`vet`], so a name can't pass the
/// check on one answer and be dialled on another.
struct FenceResolver(Reach);

/// A lookup still unanswered by now is not worth the rest of the timeout.
const DNS_TIMEOUT: Duration = Duration::from_secs(5);

impl reqwest::dns::Resolve for FenceResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let reach = self.0;
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found = tokio::time::timeout(DNS_TIMEOUT, tokio::net::lookup_host((host, 0)))
                .await
                .map_err(|_| "the lookup timed out")??;
            let vetted = vet(found.collect(), reach)?;
            Ok(Box::new(vetted.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// An error and every cause under it, as one line: reqwest buries the
/// resolver's or the redirect check's refusal a few levels down.
fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    std::iter::successors(Some(err), |e| e.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

/// [`fetch_url`], held to `reach`.
async fn fetch_url_with(args: Value, reach: Reach) -> Result<Value, String> {
    let raw = args.get("url").and_then(|v| v.as_str()).unwrap_or("");
    if raw.is_empty() {
        return Err("url is required".into());
    }
    let url = reqwest::Url::parse(raw).map_err(|e| format!("bad url: {e}"))?;
    check_url(&url, reach)?;
    let method = args
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_uppercase();
    let body = args
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let headers = args.get("headers").and_then(|v| v.as_object()).cloned();

    let redirects = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        match check_url(attempt.url(), reach) {
            Ok(()) => attempt.follow(),
            Err(why) => attempt.error(why),
        }
    });
    let client = fleetify_core::tls::http_client_builder()
        .timeout(FETCH_TIMEOUT)
        .user_agent("Mozilla/5.0 (compatible; FleetifyReverseEngineerBot/0.1)")
        .no_proxy()
        .redirect(redirects)
        .dns_resolver(std::sync::Arc::new(FenceResolver(reach)))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = match method.as_str() {
        "GET" => client.get(url),
        "POST" => client.post(url).body(body),
        m => return Err(format!("unsupported method: {m}")),
    };
    if let Some(h) = headers {
        for (k, v) in h {
            if let Some(s) = v.as_str() {
                req = req.header(&k, s);
            }
        }
    }
    let r = req
        .send()
        .await
        .map_err(|e| format!("fetch failed: {}", error_chain(&e)))?;
    let status = r.status().as_u16();
    let mut hdrs = serde_json::Map::new();
    for (k, v) in r.headers() {
        if let Ok(s) = v.to_str() {
            hdrs.insert(k.to_string(), Value::String(s.to_string()));
        }
    }
    let content_length = r.content_length();
    let (bytes, truncated) = read_capped(r, MAX_BODY).await?;
    Ok(json!({
        "status": status,
        "headers": Value::Object(hdrs),
        "body": String::from_utf8_lossy(&bytes),
        "truncated": truncated,
        "bytes": content_length.map_or(bytes.len() as u64, |n| n.max(bytes.len() as u64)),
    }))
}

/// Fetch a URL the model gives, held to the [`Reach`] the sidecar was
/// started with.
async fn fetch_url(args: Value) -> Result<Value, String> {
    fetch_url_with(args, Reach::from_env()).await
}

/// Read at most `cap` bytes of a response body, and whether there was more.
/// Stops reading at the cap: reading the whole body first and cutting it
/// afterwards held a multi-gigabyte download (or an endless stream) in
/// memory before the 2 MB cap applied.
async fn read_capped(mut r: reqwest::Response, cap: usize) -> Result<(Vec<u8>, bool), String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("read body: {e}"))? {
        let room = cap - bytes.len();
        if chunk.len() > room {
            bytes.extend_from_slice(&chunk[..room]);
            return Ok((bytes, true));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((bytes, false))
}

async fn discover_assets(args: Value) -> Result<Value, String> {
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "url is required".to_string())?
        .to_string();
    // Reuse fetch_url for the body fetch — same User-Agent + timeout +
    // 2 MB cap. We pass a synthesized args object to avoid duplicating
    // the request-building.
    let fetched = fetch_url(json!({ "url": url, "method": "GET" })).await?;
    let body = fetched
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    // Best-effort base URL = origin + dirname(path). Used when the
    // discovered asset starts with `/` (absolute path) or is relative.
    let (origin, dir) = split_origin_and_dir(&url);

    let mut scripts: Vec<String> = Vec::new();
    let mut stylesheets: Vec<String> = Vec::new();
    let mut images: Vec<String> = Vec::new();
    let mut links: Vec<String> = Vec::new();
    let mut other: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Match every `<tag … attr="value" …>` where attr ∈
    // {src, href, data-src, srcset (head only)}. We don't need a full
    // HTML parser for this — `attr="…"` and `attr='…'` are both
    // unambiguous in a sane page.
    for (attr, kind) in [
        ("src", "script_or_image"),
        ("data-src", "script_or_image"),
        ("href", "link_or_stylesheet"),
    ] {
        for raw in quoted_attr_values(&body, attr) {
            let abs = resolve_url(raw, &origin, &dir);
            if !abs.is_empty() && !seen.contains(&abs) {
                seen.insert(abs.clone());
                // Bucket by extension or context.
                let lo = abs.to_lowercase();
                let bucket = if lo.ends_with(".js") || lo.ends_with(".mjs") {
                    &mut scripts
                } else if lo.ends_with(".css") {
                    &mut stylesheets
                } else if lo.ends_with(".png")
                    || lo.ends_with(".jpg")
                    || lo.ends_with(".jpeg")
                    || lo.ends_with(".gif")
                    || lo.ends_with(".svg")
                    || lo.ends_with(".webp")
                {
                    &mut images
                } else if attr == "href" {
                    // bare-link guess
                    if abs.starts_with("http") {
                        &mut links
                    } else {
                        &mut other
                    }
                } else {
                    let _ = kind;
                    &mut other
                };
                bucket.push(abs);
            }
        }
    }

    Ok(json!({
        "url": url,
        "scripts": scripts,
        "stylesheets": stylesheets,
        "images": images,
        "links": links,
        "other": other,
    }))
}

/// Values of every quoted `attr="…"` / `attr='…'` in `body`, in document
/// order. Unquoted values are skipped. Plain substring match, so `src` also
/// sees `data-src=`; discover_assets dedups.
fn quoted_attr_values<'a>(body: &'a str, attr: &str) -> Vec<&'a str> {
    let needle = format!("{attr}=");
    let mut values = Vec::new();
    let mut i = 0usize;
    while i < body.len() {
        let Some(rel) = body[i..].find(&needle) else {
            break;
        };
        let start = i + rel + needle.len();
        if start >= body.len() {
            break;
        }
        let quote = body.as_bytes()[start];
        if quote != b'"' && quote != b'\'' {
            // Resume at `start`, right after the ASCII `=`, so always a char
            // boundary. `start + 1` can land inside a multi-byte letter,
            // where the next `body[i..]` would panic. The needle ends before
            // `start`, so the next `find` cannot match it again.
            i = start;
            continue;
        }
        let body_start = start + 1;
        let Some(rel_end) = body[body_start..].find(quote as char) else {
            break;
        };
        values.push(&body[body_start..body_start + rel_end]);
        i = body_start + rel_end + 1;
    }
    values
}

fn split_origin_and_dir(url: &str) -> (String, String) {
    // Returns (origin, dirname-of-path). Best-effort lex split.
    let after_scheme = if let Some(rest) = url.strip_prefix("https://") {
        format!("https://{rest}")
    } else if let Some(rest) = url.strip_prefix("http://") {
        format!("http://{rest}")
    } else {
        return (String::new(), String::new());
    };
    let scheme_end = after_scheme.find("://").map(|i| i + 3).unwrap_or(0);
    let after_scheme_body = &after_scheme[scheme_end..];
    let path_pos = after_scheme_body
        .find('/')
        .unwrap_or(after_scheme_body.len());
    let origin: String = after_scheme[..scheme_end + path_pos].to_string();
    let mut path = after_scheme[scheme_end + path_pos..].to_string();
    // Strip query / fragment.
    if let Some(q) = path.find('?') {
        path.truncate(q);
    }
    if let Some(h) = path.find('#') {
        path.truncate(h);
    }
    // dirname.
    let dir = match path.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => path[..=i].to_string(),
        None => "/".to_string(),
    };
    (origin, dir)
}

fn resolve_url(raw: &str, origin: &str, dir: &str) -> String {
    let r = raw.trim();
    if r.is_empty() {
        return String::new();
    }
    if r.starts_with("http://") || r.starts_with("https://") {
        return r.to_string();
    }
    if let Some(rest) = r.strip_prefix("//") {
        // Protocol-relative — assume https.
        return format!("https://{rest}");
    }
    if let Some(rest) = r.strip_prefix('/') {
        if origin.is_empty() {
            return r.to_string();
        }
        return format!("{origin}/{rest}");
    }
    // Mailto / javascript: → drop.
    if r.starts_with("mailto:") || r.starts_with("javascript:") || r.starts_with("#") {
        return String::new();
    }
    if origin.is_empty() {
        return r.to_string();
    }
    format!("{origin}{dir}{r}")
}

/// Walk `content` looking for endpoint patterns (absolute URLs +
/// fetch('/relative') + `url:`/`endpoint:` config keys). Pure function:
/// no env, no I/O, no async dependency.
fn find_endpoints(args: Value) -> Result<Value, String> {
    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "content is required".to_string())?;
    let base = args
        .get("base_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim_end_matches('/');
    let limit = args
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(200)
        .clamp(1, 500) as usize;

    let mut hits: Vec<(String, String)> = Vec::new(); // (url, context)
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    // 1. Absolute http(s):// URLs.
    let mut i = 0usize;
    let bytes = content.as_bytes();
    while i < bytes.len() {
        let slice = &content[i..];
        let pos_http = slice.find("http://");
        let pos_https = slice.find("https://");
        let next = match (pos_http, pos_https) {
            (Some(a), Some(b)) => Some(i + a.min(b)),
            (Some(a), None) => Some(i + a),
            (None, Some(b)) => Some(i + b),
            (None, None) => None,
        };
        let Some(start) = next else { break };
        // Walk forward as long as we're in URL-safe chars.
        let url_safe = |c: char| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '/' | ':'
                        | '?'
                        | '&'
                        | '='
                        | '#'
                        | '.'
                        | '-'
                        | '_'
                        | '~'
                        | '%'
                        | '+'
                        | ','
                        | '@'
                )
        };
        let mut end = start;
        for c in content[start..].chars() {
            if url_safe(c) {
                end += c.len_utf8();
            } else {
                break;
            }
        }
        let raw = content[start..end].trim_end_matches(|c: char| {
            matches!(c, '.' | ',' | ';' | ':' | ')' | ']' | '}' | '"' | '\'')
        });
        if raw.len() > 8 {
            push_hit(content, start, end, raw, &mut hits, &mut seen, limit);
        }
        i = end.max(start + 1);
        if hits.len() >= limit {
            break;
        }
    }

    // 2. fetch('…') / fetch("…") string literals.
    if hits.len() < limit {
        let mut j = 0usize;
        while j < bytes.len() {
            let slice = &content[j..];
            let Some(rel) = slice.find("fetch(") else {
                break;
            };
            let after = j + rel + "fetch(".len();
            // Skip whitespace.
            let mut k = after;
            for c in content[after..].chars() {
                if c.is_whitespace() {
                    k += c.len_utf8();
                } else {
                    break;
                }
            }
            let quote = content.as_bytes().get(k).copied();
            if matches!(quote, Some(b'\'') | Some(b'"') | Some(b'`')) {
                let q = quote.unwrap() as char;
                let body_start = k + 1;
                if let Some(rel_end) = content[body_start..].find(q) {
                    let path = &content[body_start..body_start + rel_end];
                    if !path.is_empty() && (path.starts_with('/') || path.starts_with("http")) {
                        let resolved = if !base.is_empty() && path.starts_with('/') {
                            format!("{base}{path}")
                        } else {
                            path.to_string()
                        };
                        push_hit(
                            content,
                            after,
                            body_start + rel_end,
                            &resolved,
                            &mut hits,
                            &mut seen,
                            limit,
                        );
                    }
                    j = body_start + rel_end + 1;
                    continue;
                }
            }
            j = after;
            if hits.len() >= limit {
                break;
            }
        }
    }

    let entries: Vec<Value> = hits
        .into_iter()
        .map(|(url, context)| {
            json!({
                "url": url,
                "context": context,
            })
        })
        .collect();
    Ok(json!({ "endpoints": entries, "count": entries.len() }))
}

fn push_hit(
    content: &str,
    start: usize,
    end: usize,
    url: &str,
    hits: &mut Vec<(String, String)>,
    seen: &mut std::collections::HashSet<String>,
    limit: usize,
) {
    if hits.len() >= limit || seen.contains(url) {
        return;
    }
    seen.insert(url.to_string());
    // ~60 bytes either side, each edge backed off to a character boundary:
    // slicing inside a multi-byte letter panics. Past the end clamps to len.
    let ctx_start = content.floor_char_boundary(start.saturating_sub(60));
    let ctx_end = content.floor_char_boundary(end + 60);
    let context: String = content[ctx_start..ctx_end]
        .chars()
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    hits.push((url.to_string(), context));
}

async fn save_asset(args: Value) -> Result<Value, String> {
    use base64::Engine;
    let filename = args
        .get("filename")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let encoding = args
        .get("encoding")
        .and_then(|v| v.as_str())
        .unwrap_or("utf-8")
        .to_string();
    let project = std::env::var("FLEETIFY_PROJECT_PATH")
        .map_err(|_| "FLEETIFY_PROJECT_PATH env var missing".to_string())?;
    let bytes: Vec<u8> = match encoding.as_str() {
        "utf-8" => content.into_bytes(),
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(content.trim())
            .map_err(|e| format!("base64 decode: {e}"))?,
        other => return Err(format!("unsupported encoding: {other}")),
    };
    let path = write_asset(std::path::Path::new(&project), &filename, &bytes)?;
    Ok(json!({
        "path": path.to_string_lossy(),
        "bytes": std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
    }))
}

/// Why [`write_asset`] refuses a file name, or `None` for a plain file
/// name: no separators, no `..`, no `:` (on Windows `C:x` names a file
/// relative to another drive, and `x:y` a stream of `x`), no control
/// characters, and not a Windows device name (`CON`, `NUL`, `COM1`, …).
fn bad_asset_name(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name.contains("..") {
        return Some("filename must be a leaf name (no separators or '..')");
    }
    if name.contains(['/', '\\', ':']) {
        return Some("filename must be a leaf name (no separators or ':')");
    }
    if name.chars().any(char::is_control) {
        return Some("filename must not contain control characters");
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        return Some("filename must not be a device name");
    }
    None
}

/// `dir`, made sure to be a real folder: created when missing, and refused
/// when it is a symlink or not a folder.
fn real_dir(dir: &std::path::Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "{} is a symlink; nothing is saved through it",
            dir.display()
        )),
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(format!("{} is not a folder", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(dir).map_err(|e| format!("create {}: {e}", dir.display()))
        }
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

/// Write `bytes` as `filename` under `<project>/.fleetify/reveng-assets/`.
/// The project is resolved first, and both folders below it must be real
/// folders, so nothing lands outside the project. The file is written to a
/// fresh temporary file in that folder and then renamed over the name: an
/// asset that is a symlink is replaced, never written through.
fn write_asset(project: &std::path::Path, filename: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if let Some(why) = bad_asset_name(filename) {
        return Err(why.into());
    }
    let project = std::fs::canonicalize(project)
        .map_err(|e| format!("project folder {}: {e}", project.display()))?;
    if !project.is_dir() {
        return Err(format!("project {} is not a folder", project.display()));
    }
    let base = project.join(".fleetify");
    real_dir(&base)?;
    let dir = base.join("reveng-assets");
    real_dir(&dir)?;
    let path = dir.join(filename);

    let mut tmp = None;
    for attempt in 0..16u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let candidate = dir.join(format!(
            ".save-asset.{}.{nanos}.{attempt}.tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                tmp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("write {filename}: {e}")),
        }
    }
    let Some((tmp_path, mut file)) = tmp else {
        return Err(format!("write {filename}: no free temporary name"));
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp_path, &path)) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("write {filename}: {e}"));
    }
    Ok(path)
}

// Allow Write import — only used inside `tokio::io::AsyncWriteExt` paths
// when `stdout` flushing.
fn _ensure_write_in_scope() {
    let _ = std::io::stdout().lock().write(b"");
}

// (base64 is a direct dep — pinned in Cargo.toml. No marker needed.)

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder under the system temp folder, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "reveng-test-{}-{}-{nanos}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn assets(project: &std::path::Path) -> PathBuf {
        project.join(".fleetify").join("reveng-assets")
    }

    #[test]
    fn save_asset_writes_into_the_project_and_replaces_an_earlier_copy() {
        let project = Scratch::new();
        let path = write_asset(project.path(), "app.js", b"one").unwrap();
        assert_eq!(path, assets(project.path()).join("app.js"));
        write_asset(project.path(), "app.js", b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        // Nothing but the asset is left behind in the folder.
        let names: Vec<_> = std::fs::read_dir(assets(project.path()))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["app.js"]);
    }

    #[test]
    fn save_asset_refuses_names_that_are_not_a_plain_file_name() {
        let project = Scratch::new();
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:x",
            "D:",
            "a:b",
            "x\u{0}y",
            "x\ny",
            "x\u{7f}",
            "\u{1b}[31m",
            "CON",
            "nul.txt",
            "Com1.js",
            "lpt9",
        ] {
            assert!(
                write_asset(project.path(), name, b"x").is_err(),
                "{name:?} must be refused"
            );
        }
        assert!(!project.path().join(".fleetify").exists());
    }

    #[test]
    fn save_asset_refuses_a_project_that_is_not_a_folder() {
        let project = Scratch::new();
        let file = project.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(write_asset(&file, "a.js", b"x").is_err());
        assert!(write_asset(&project.path().join("missing"), "a.js", b"x").is_err());
    }

    /// A planted symlink for the asset folder, or for either folder on the way,
    /// could point anywhere: the save is refused and nothing lands there.
    #[cfg(unix)]
    #[test]
    fn save_asset_refuses_a_symlinked_folder() {
        let elsewhere = Scratch::new();
        let project = Scratch::new();
        std::os::unix::fs::symlink(elsewhere.path(), project.path().join(".fleetify")).unwrap();
        assert!(write_asset(project.path(), "a.js", b"x").is_err());

        let project = Scratch::new();
        std::fs::create_dir(project.path().join(".fleetify")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), assets(project.path())).unwrap();
        assert!(write_asset(project.path(), "a.js", b"x").is_err());

        assert!(std::fs::read_dir(elsewhere.path())
            .unwrap()
            .next()
            .is_none());
    }

    /// An asset that is a symlink is replaced, not written through.
    #[cfg(unix)]
    #[test]
    fn save_asset_replaces_a_symlinked_file_instead_of_writing_through_it() {
        let elsewhere = Scratch::new();
        let target = elsewhere.path().join("victim");
        std::fs::write(&target, "keep").unwrap();
        let project = Scratch::new();
        std::fs::create_dir_all(assets(project.path())).unwrap();
        let link = assets(project.path()).join("a.js");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        write_asset(project.path(), "a.js", b"new").unwrap();

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert!(!std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&link).unwrap(), b"new");
    }

    /// A body far over the cap is read only up to it.
    #[tokio::test]
    async fn fetch_url_stops_reading_at_the_cap() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let total = MAX_BODY * 3;
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = sock.read(&mut req);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\n\r\n");
            let _ = sock.write_all(head.as_bytes());
            let chunk = vec![b'a'; 64 * 1024];
            for _ in 0..total / chunk.len() + 1 {
                // Fails once the client hangs up, which is the point.
                if sock.write_all(&chunk).is_err() {
                    break;
                }
            }
        });
        let out = fetch_url_with(json!({ "url": format!("http://{addr}/") }), Reach::Local)
            .await
            .unwrap();
        assert_eq!(out["truncated"], true);
        assert_eq!(out["body"].as_str().unwrap().len(), MAX_BODY);
        assert_eq!(out["bytes"], total);
    }

    fn url(s: &str) -> reqwest::Url {
        reqwest::Url::parse(s).unwrap()
    }

    #[test]
    fn a_fetch_reaches_only_public_http_urls_by_default() {
        for bad in [
            "file:///etc/passwd",
            "ftp://example.com/x",
            "gopher://example.com/",
            "http://127.0.0.1/",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://10.0.0.1/",
            "http://192.168.1.1:8080/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[fd00:ec2::254]/",
            "http://0.0.0.0/",
            "http://localhost:3000/",
            "http://app.localhost/",
            "http://LOCALHOST./",
            "http://intranet/",
            "http://printer.local/",
            "http://metadata.google.internal/",
            "http://router.lan/",
            "http://nas.home.arpa/",
        ] {
            assert!(
                check_url(&url(bad), Reach::Public).is_err(),
                "{bad} must be refused"
            );
        }
        for ok in [
            "https://example.com/",
            "http://example.com:8080/app.js",
            "https://93.184.215.14/",
            "https://[2606:4700::1111]/",
        ] {
            assert_eq!(check_url(&url(ok), Reach::Public), Ok(()), "{ok}");
        }
    }

    /// With local targets allowed, loopback and private addresses are fine,
    /// but link-local ones, where metadata services answer, never are.
    #[test]
    fn a_fetch_allowed_local_targets_still_refuses_metadata_addresses() {
        for ok in [
            "http://127.0.0.1:3000/",
            "http://localhost:5173/",
            "http://192.168.1.10/",
            "http://[::1]:8080/",
            "http://devbox/",
        ] {
            assert_eq!(check_url(&url(ok), Reach::Local), Ok(()), "{ok}");
        }
        for bad in [
            "http://169.254.169.254/",
            "http://100.100.100.200/latest/meta-data/",
            "http://192.0.0.192/opc/v2/instance/",
            "http://[fe80::1]/",
            "http://[fd00:ec2::254]/",
            "http://[::ffff:169.254.169.254]/",
            "http://metadata.google.internal/",
            "http://metadata.goog/",
            "file:///etc/passwd",
        ] {
            assert!(
                check_url(&url(bad), Reach::Local).is_err(),
                "{bad} must be refused"
            );
        }
    }

    #[test]
    fn the_resolver_takes_all_public_answers_or_none() {
        let public: std::net::SocketAddr = "93.184.215.14:0".parse().unwrap();
        let lo: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
        let meta: std::net::SocketAddr = "169.254.169.254:0".parse().unwrap();
        assert_eq!(vet(vec![public], Reach::Public), Ok(vec![public]));
        assert!(vet(vec![], Reach::Public).is_err());
        assert!(vet(vec![lo], Reach::Public).is_err());
        assert!(vet(vec![public, lo], Reach::Public).is_err());
        assert_eq!(vet(vec![lo], Reach::Local), Ok(vec![lo]));
        assert!(vet(vec![meta], Reach::Local).is_err());
        for other in ["100.100.100.200:0", "192.0.0.192:0"] {
            let addr: std::net::SocketAddr = other.parse().unwrap();
            assert!(vet(vec![addr], Reach::Local).is_err(), "{other}");
        }
        assert!(vet(vec![lo, meta], Reach::Local).is_err());
    }

    #[tokio::test]
    async fn the_resolver_refuses_a_name_that_resolves_to_loopback() {
        let name: reqwest::dns::Name = "localhost".parse().unwrap();
        assert!(
            reqwest::dns::Resolve::resolve(&FenceResolver(Reach::Public), name)
                .await
                .is_err()
        );
    }

    /// A refused URL is never dialled.
    #[tokio::test]
    async fn a_local_url_is_refused_without_a_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        for target in [
            format!("http://{addr}/"),
            format!("http://localhost:{}/", addr.port()),
        ] {
            let err = fetch_url_with(json!({ "url": target }), Reach::Public)
                .await
                .expect_err(&target);
            assert!(err.contains("public"), "{target}: {err}");
            assert!(
                !err.contains("FLEETIFY_REVENG_ALLOW_LOCAL"),
                "the model is told nothing about the setting: {err}"
            );
        }
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "a refused URL was dialled"
        );
    }

    /// A local server that answers each request with `head` and no body.
    fn answer_with(head: String) -> std::net::SocketAddr {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for sock in listener.incoming() {
                let Ok(mut sock) = sock else { break };
                let mut req = [0u8; 1024];
                let _ = sock.read(&mut req);
                let _ = sock.write_all(head.as_bytes());
            }
        });
        addr
    }

    /// Every redirect is checked like the first URL: a page can't send the
    /// fetch to a metadata address, or to a local one by default.
    #[tokio::test]
    async fn a_redirect_is_checked_like_the_first_url() {
        let ok = answer_with("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".into());
        let to_ok = answer_with(format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{ok}/\r\nContent-Length: 0\r\n\r\n"
        ));
        let out = fetch_url_with(json!({ "url": format!("http://{to_ok}/") }), Reach::Local)
            .await
            .unwrap();
        assert_eq!(out["body"], "ok");

        for location in [
            "http://169.254.169.254/latest/meta-data/",
            "http://[fd00:ec2::254]/",
        ] {
            let redirecting = answer_with(format!(
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n"
            ));
            let err = fetch_url_with(
                json!({ "url": format!("http://{redirecting}/") }),
                Reach::Local,
            )
            .await
            .expect_err(location);
            assert!(err.contains("refused"), "{location}: {err}");
        }

        // A redirect to anything but http(s) isn't followed at all: the
        // redirect itself comes back.
        let to_file = answer_with(
            "HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n"
                .into(),
        );
        let out = fetch_url_with(json!({ "url": format!("http://{to_file}/") }), Reach::Local)
            .await
            .unwrap();
        assert_eq!(out["status"], 302);
    }

    #[test]
    fn local_targets_need_the_opt_in() {
        assert_eq!(Reach::from_value(None), Reach::Public);
        assert_eq!(Reach::from_value(Some("0")), Reach::Public);
        assert_eq!(Reach::from_value(Some("yes")), Reach::Public);
        assert_eq!(Reach::from_value(Some("1")), Reach::Local);
    }

    /// Regression: each hit's context window reaches 60 bytes either side
    /// of the URL, and a window edge inside a multi-byte letter panicked.
    /// Fetched bundles are full of Turkish, CJK and emoji string literals.
    #[test]
    fn find_endpoints_context_never_splits_a_letter() {
        let url = "https://api.example.com/v1/items";
        let content = format!("{}a{url} {}", "ş".repeat(40), "ğ".repeat(40));
        let start = content.find(url).unwrap();
        let end = start + url.len();
        assert!(
            !content.is_char_boundary(start - 60) && !content.is_char_boundary(end + 60),
            "fixture must put both window edges inside a letter"
        );

        let out = find_endpoints(json!({ "content": content })).unwrap();

        assert_eq!(out["count"], 1);
        assert_eq!(out["endpoints"][0]["url"], url);
        let context = out["endpoints"][0]["context"].as_str().unwrap();
        assert!(context.contains(url), "{context}");
    }

    /// Regression: an unquoted value made the scan resume one byte past the
    /// `=`, inside the first letter here, and slicing there panicked. Tool
    /// calls run inline, so the panic took the whole sidecar down.
    #[test]
    fn quoted_attr_values_skips_unquoted_non_ascii_value() {
        assert!(quoted_attr_values("<a href=ürünler.html>", "href").is_empty());
    }

    /// Same crash from a Windows-1254 page: fetch_url's lossy decode turns
    /// `\xFC` into U+FFFD, which is 3 bytes.
    #[test]
    fn quoted_attr_values_skips_unquoted_replacement_char_value() {
        assert!(quoted_attr_values("<a href=\u{FFFD}r\u{FFFD}nler.html>", "href").is_empty());
    }

    #[test]
    fn quoted_attr_values_extracts_quoted_non_ascii_value() {
        assert_eq!(
            quoted_attr_values(r#"<a href="ürünler.html">"#, "href"),
            vec!["ürünler.html"]
        );
    }

    /// discover_assets buckets values in the order they come back and keeps
    /// the first sighting of a URL, so document order is part of the contract.
    #[test]
    fn quoted_attr_values_keeps_document_order_past_unquoted_values() {
        assert_eq!(
            quoted_attr_values(
                r#"<img src=ü.png><img src="a.png"><script src='b.js'>"#,
                "src"
            ),
            vec!["a.png", "b.js"]
        );
    }
}
