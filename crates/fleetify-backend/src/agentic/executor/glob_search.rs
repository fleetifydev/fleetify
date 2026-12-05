//! The `glob` tool: workspace paths matching a pattern.

use super::*;

pub(super) async fn exec_glob(input: &Value, ws: &Workspace) -> Result<String> {
    let pattern = input
        .get("pattern")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `pattern`"))?;
    let ws_root = ws.root().to_path_buf();
    let pat = glob::Pattern::new(pattern).map_err(|e| anyhow!("invalid glob `{pattern}`: {e}"))?;

    let result = tokio::task::spawn_blocking(move || -> Result<String> {
        let mut hits: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
        const MAX_HITS: usize = 100;

        for entry in walkdir::WalkDir::new(&ws_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| !is_noise_dir(e))
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let rel = entry.path().strip_prefix(&ws_root).unwrap_or(entry.path());
            if !pat.matches(&rel.to_string_lossy()) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            hits.push((mtime, entry.path().to_path_buf()));
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.0)); // newest first
        let truncated = hits.len() > MAX_HITS;
        hits.truncate(MAX_HITS);

        if hits.is_empty() {
            return Ok("(no matches)".into());
        }
        let mut out = String::with_capacity(hits.len() * 64);
        for (_, p) in &hits {
            let rel = p.strip_prefix(&ws_root).unwrap_or(p);
            out.push_str(&rel.to_string_lossy());
            out.push('\n');
        }
        if truncated {
            out.push_str(&format!("[truncated at {MAX_HITS} matches]\n"));
        }
        Ok(out)
    })
    .await
    .map_err(|e| anyhow!("glob task panicked: {e}"))??;
    Ok(result)
}
