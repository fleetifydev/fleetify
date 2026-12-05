//! The `edit_file` tool.

use super::*;

pub(super) async fn exec_edit_file(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `path`"))?;
    let old_string = input
        .get("old_string")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `old_string`"))?;
    let new_string = input
        .get("new_string")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `new_string`"))?;
    let replace_all = input
        .get("replace_all")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resolved = ws.resolve(path)?;
    let content = tokio::fs::read_to_string(&resolved)
        .await
        .map_err(|e| anyhow!("read {}: {e}", resolved.display()))?;

    let (new_content, replacements) =
        apply_edit(&content, path, old_string, new_string, replace_all)?;
    tokio::fs::write(&resolved, &new_content)
        .await
        .map_err(|e| anyhow!("write {}: {e}", resolved.display()))?;
    Ok(edited_text(path, replacements))
}

/// `edit_file`'s rules, applied to `content` (the file at `path`): the new
/// content and how many replacements it made.
pub(crate) fn apply_edit(
    content: &str,
    path: &str,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
) -> Result<(String, usize)> {
    // An empty `old_string` matches between every pair of characters: with
    // `replace_all` it would splice `new_string` throughout the file. Only
    // an empty file has exactly one such spot, so allow it there alone.
    if old_string.is_empty() && !content.is_empty() {
        return Err(anyhow!(
            "`old_string` must not be empty; quote the text to replace, or use write_file to rewrite {path}"
        ));
    }

    let count = content.matches(old_string).count();
    if count == 0 {
        return Err(anyhow!("`old_string` not found in {}", path));
    }
    if count > 1 && !replace_all {
        return Err(anyhow!(
            "`old_string` appears {count} times in {}; pass replace_all=true or add more surrounding context to disambiguate",
            path
        ));
    }
    let new_content = if replace_all {
        content.replace(old_string, new_string)
    } else {
        // Single match: replacen(_, _, 1) == replace(_, _).
        content.replacen(old_string, new_string, 1)
    };
    let replacements = if replace_all { count } else { 1 };
    Ok((new_content, replacements))
}

/// What `edit_file` says once it made `replacements` in `path`.
pub(crate) fn edited_text(path: &str, replacements: usize) -> String {
    format!(
        "edited {} ({replacements} replacement{})",
        path,
        if replacements == 1 { "" } else { "s" }
    )
}
