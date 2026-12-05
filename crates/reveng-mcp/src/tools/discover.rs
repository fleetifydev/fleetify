//! `discover_assets`: fetch a page and list the assets it references.

use serde_json::{json, Value};

use super::fetch::fetch_url;

pub(crate) async fn discover_assets(args: Value) -> Result<Value, String> {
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
pub(crate) fn quoted_attr_values<'a>(body: &'a str, attr: &str) -> Vec<&'a str> {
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
