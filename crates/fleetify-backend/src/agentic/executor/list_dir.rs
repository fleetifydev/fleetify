//! The `list_dir` tool.

use super::*;

pub(super) async fn exec_list_dir(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input.get("path").and_then(|v| v.as_str()).unwrap_or(".");
    let include_hidden = input
        .get("include_hidden")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resolved = ws.resolve(path)?;
    let mut entries = tokio::fs::read_dir(&resolved)
        .await
        .map_err(|e| anyhow!("read_dir {}: {e}", resolved.display()))?;

    let mut items: Vec<(String, bool)> = Vec::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| anyhow!("next_entry: {e}"))?
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry
            .file_type()
            .await
            .map(|ft| ft.is_dir())
            .unwrap_or(false);
        items.push((name, is_dir));
    }
    // Dirs first, then files, both alphabetical — readable for the model
    // and predictable for snapshot-style tests.
    items.sort_by(|a, b| match (a.1, b.1) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.0.cmp(&b.0),
    });

    if items.is_empty() {
        return Ok(format!("(empty: {path})"));
    }
    let mut out = String::with_capacity(items.len() * 16);
    for (name, is_dir) in items {
        out.push_str(&name);
        if is_dir {
            out.push('/');
        }
        out.push('\n');
    }
    Ok(out)
}
