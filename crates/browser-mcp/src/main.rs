//! `fleet-browser-mcp` — thin stdio MCP server. It exposes the browser
//! tools to the agent but owns NO browser of its own: each tool call is
//! forwarded to the backend's shared browser service
//! (`POST /api/internal/browser/action`), so the agent and the user's
//! Browser panel drive the SAME page. Mirrors the memory-mcp pattern
//! (sidecar = thin client of the backend).
//!
//! Env:
//!   FLEETIFY_BACKEND_URL     — backend base (default http://127.0.0.1:8765)
//!   FLEETIFY_INTERNAL_SECRET — loopback auth for the action endpoint

// Agent CLIs start this server with its standard streams piped, and not all of
// them stop Windows from opening a console window for a console program. A
// GUI-subsystem program gets no console, and this one needs none: it uses only
// the standard streams it inherits (Rust reads a missing one as end of input
// and drops what is written to it).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::time::Duration;

use anyhow::Result;
use mcp_stdio::{Server, SECRET_HEADER};
use serde_json::{json, Value};

const ACTION_TIMEOUT: Duration = Duration::from_secs(60);

const SERVER: Server = Server {
    name: "fleet-browser-mcp",
    version: env!("CARGO_PKG_VERSION"),
    tools: tools_list,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    mcp_stdio::serve(&SERVER, call_action).await
}

/// The reply to one JSON-RPC message (`mcp_stdio::handle`).
#[cfg(test)]
async fn handle(msg: Value) -> Option<Value> {
    mcp_stdio::handle(&SERVER, msg, call_action).await
}

/// Forward one tool call to the backend's shared browser.
async fn call_action(name: String, args: Value) -> Result<Value, String> {
    let backend = mcp_stdio::backend_url_from_env();
    let secret = std::env::var("FLEETIFY_INTERNAL_SECRET").unwrap_or_default();
    // Never through a proxy, which would see the internal secret
    // (fleetify_core::loopback).
    let client = fleetify_core::loopback::http_client_builder()
        .build()
        .map_err(|e| format!("HTTP client: {e}"))?;
    let resp = client
        .post(format!("{backend}/api/internal/browser/action"))
        .header(SECRET_HEADER, secret)
        .json(&json!({ "name": name, "args": args }))
        .timeout(ACTION_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("browser backend unreachable: {e}"))?;
    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("bad browser response: {e}"))?;
    if v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(v
            .get("error")
            .and_then(|e| e.as_str())
            .unwrap_or("browser action failed")
            .to_string())
    }
}

fn tools_list() -> Value {
    json!([
        {
            "name": "navigate",
            "description": "Navigate the shared browser to a URL and wait for load. Returns the final URL + page title.",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string", "description": "Absolute URL to open." } },
                "required": ["url"]
            }
        },
        {
            "name": "read_page",
            "description": "Read the current page as visible text (default) or raw HTML, capped at 40k chars.",
            "inputSchema": {
                "type": "object",
                "properties": { "format": { "type": "string", "enum": ["text", "html"], "default": "text" } }
            }
        },
        {
            "name": "click",
            "description": "Click the first element matching a CSS selector on the current page.",
            "inputSchema": {
                "type": "object",
                "properties": { "selector": { "type": "string", "description": "CSS selector to click." } },
                "required": ["selector"]
            }
        },
        {
            "name": "fill",
            "description": "Focus an input matching a CSS selector and type a value into it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "selector": { "type": "string", "description": "CSS selector of the input." },
                    "value": { "type": "string", "description": "Text to type." }
                },
                "required": ["selector", "value"]
            }
        },
        {
            "name": "inspect",
            "description": "Inspect the first element matching a CSS selector: selector path, XPath, bounding box, key attributes, curated computed styles, and React/Vue component + dev source file when detectable.",
            "inputSchema": {
                "type": "object",
                "properties": { "selector": { "type": "string", "description": "CSS selector of the element to inspect." } },
                "required": ["selector"]
            }
        },
        {
            "name": "back",
            "description": "Go back one entry in the browser history.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "forward",
            "description": "Go forward one entry in the browser history.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "reload",
            "description": "Reload the current page.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "screenshot",
            "description": "Capture a PNG screenshot of the current viewport (base64).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "eval",
            "description": "Evaluate a JavaScript expression in the page and return its JSON-serialisable result.",
            "inputSchema": {
                "type": "object",
                "properties": { "script": { "type": "string", "description": "JS expression to evaluate." } },
                "required": ["script"]
            }
        }
    ])
}

#[cfg(test)]
mod tests;
