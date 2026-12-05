//! The `grep` tool: a regex search over the workspace.

use super::*;

pub(super) async fn exec_grep(input: &Value, ws: &Workspace) -> Result<String> {
    let pattern = input
        .get("pattern")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `pattern`"))?;
    let path = input.get("path").and_then(|v| v.as_str()).unwrap_or(".");
    let glob_pattern = input.get("glob").and_then(|v| v.as_str());

    let resolved_root = ws.resolve(path)?;
    let re = regex::Regex::new(pattern).map_err(|e| anyhow!("invalid regex `{pattern}`: {e}"))?;
    let glob_matcher = glob_pattern
        .map(|g| glob::Pattern::new(g).map_err(|e| anyhow!("invalid glob `{g}`: {e}")))
        .transpose()?;

    // Walk synchronously on a blocking thread — walkdir is sync and the
    // I/O might be heavy on large trees.
    let ws_root = ws.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || -> Result<String> {
        let mut matches: Vec<String> = Vec::new();
        let mut visited = 0usize;
        const MAX_MATCHES: usize = 100;
        const MAX_FILES: usize = 5000;

        for entry in walkdir::WalkDir::new(&resolved_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| !is_noise_dir(e))
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            if let Some(m) = &glob_matcher {
                let rel = entry.path().strip_prefix(&ws_root).unwrap_or(entry.path());
                if !m.matches(&rel.to_string_lossy()) {
                    continue;
                }
            }
            visited += 1;
            if visited > MAX_FILES {
                matches.push(format!("[stopped after scanning {MAX_FILES} files]"));
                break;
            }
            let Ok(content) = std::fs::read_to_string(entry.path()) else {
                continue; // Binary or unreadable — skip silently.
            };
            for (lineno, line) in content.lines().enumerate() {
                if re.is_match(line) {
                    let rel = entry.path().strip_prefix(&ws_root).unwrap_or(entry.path());
                    matches.push(format!("{}:{}: {}", rel.display(), lineno + 1, line));
                    if matches.len() >= MAX_MATCHES {
                        break;
                    }
                }
            }
            if matches.len() >= MAX_MATCHES {
                matches.push(format!("[truncated at {MAX_MATCHES} matches]"));
                break;
            }
        }
        if matches.is_empty() {
            Ok("(no matches)".into())
        } else {
            Ok(matches.join("\n"))
        }
    })
    .await
    .map_err(|e| anyhow!("grep task panicked: {e}"))??;
    Ok(result)
}
