//! The `write_file` tool.

use super::*;

pub(super) async fn exec_write_file(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `path`"))?;
    let content = input
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `content`"))?;

    let resolved = ws.resolve(path)?;
    if let Some(parent) = resolved.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| anyhow!("mkdir -p {}: {e}", parent.display()))?;
    }
    tokio::fs::write(&resolved, content)
        .await
        .map_err(|e| anyhow!("write {}: {e}", resolved.display()))?;
    Ok(format!("wrote {} ({} bytes)", path, content.len()))
}
