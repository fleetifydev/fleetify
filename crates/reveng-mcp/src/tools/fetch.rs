//! `fetch_url`: fetch a URL the model gives, held to the sidecar's
//! [`Reach`], with its body capped at [`MAX_BODY`].

use std::time::Duration;

use serde_json::{json, Value};

use crate::guard::{check_url, FenceResolver, Reach};

pub(crate) const MAX_BODY: usize = 2_000_000; // 2 MB ceiling on fetched body bytes
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// An error and every cause under it, as one line: reqwest buries the
/// resolver's or the redirect check's refusal a few levels down.
fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    std::iter::successors(Some(err), |e| e.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

/// [`fetch_url`], held to `reach`.
pub(crate) async fn fetch_url_with(args: Value, reach: Reach) -> Result<Value, String> {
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
pub(crate) async fn fetch_url(args: Value) -> Result<Value, String> {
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
