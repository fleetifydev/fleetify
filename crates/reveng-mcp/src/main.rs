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

use anyhow::Result;
use mcp_stdio::Server;
use serde_json::{json, Value};

use tools::discover::discover_assets;
use tools::endpoints::find_endpoints;
use tools::fetch::fetch_url;
use tools::save::save_asset;

mod guard;
mod tools;

const SERVER: Server = Server {
    name: "fleet-reveng-mcp",
    version: env!("CARGO_PKG_VERSION"),
    tools: tools_list,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    mcp_stdio::serve(&SERVER, call).await
}

/// The reply to one JSON-RPC message (`mcp_stdio::handle`).
#[cfg(test)]
async fn handle(msg: Value) -> Option<Value> {
    mcp_stdio::handle(&SERVER, msg, call).await
}

/// Run the tool `name`.
async fn call(name: String, args: Value) -> Result<Value, String> {
    match name.as_str() {
        "fetch_url" => fetch_url(args).await,
        "save_asset" => save_asset(args).await,
        "find_endpoints" => find_endpoints(args),
        "discover_assets" => discover_assets(args).await,
        other => Err(format!("unknown tool: {other}")),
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

#[cfg(test)]
mod tests;
