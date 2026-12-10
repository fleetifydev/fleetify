//! The `read_file` tool.

use super::*;

/// Largest file `read_file` loads. It reads the whole file to number its
/// lines, so a multi-gigabyte log would be pulled into memory for a
/// 2000-line window; the model can page through such a file with
/// `run_command` (`sed -n`, `tail`) or search it with `grep`.
pub(super) const MAX_READ_FILE_BYTES: u64 = 32 * 1024 * 1024;

// ----- per-tool implementations ---------------------------------------

pub(super) async fn exec_read_file(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `path`"))?;
    let offset = input.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let limit = input.get("limit").and_then(|v| v.as_u64()).unwrap_or(2000) as usize;

    let resolved = ws.resolve(path)?;
    let size = tokio::fs::metadata(&resolved)
        .await
        .map_err(|e| anyhow!("read {}: {e}", resolved.display()))?
        .len();
    if size > MAX_READ_FILE_BYTES {
        return Err(anyhow!(
            "{path} is {size} bytes, over the {MAX_READ_FILE_BYTES}-byte read_file limit; \
             search it with grep or read part of it with run_command (e.g. sed -n '1,200p')"
        ));
    }
    let bytes = tokio::fs::read(&resolved)
        .await
        .map_err(|e| anyhow!("read {}: {e}", resolved.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(number_lines(&text, offset, limit))
}

/// `read_file`'s view of `text`: up to `limit` lines from line `offset`
/// (0-based), each after its 1-based number, then a note when there is
/// more, or `(empty file)`.
pub(crate) fn number_lines(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let start = offset.min(total);
    let end = (start.saturating_add(limit)).min(total);
    let slice = &lines[start..end];

    // Prefix each line with its 1-indexed number so subsequent edit_file
    // calls can refer back unambiguously when picking old_string.
    let slice_bytes: usize = slice.iter().map(|line| line.len() + 8).sum();
    let mut out = String::with_capacity(slice_bytes.min(MAX_TOOL_OUTPUT + 1024));
    for (i, line) in slice.iter().enumerate() {
        let lineno = start + i + 1;
        let _ = writeln!(out, "{lineno:>6}\t{line}");
    }
    if end < total {
        let _ = writeln!(
            out,
            "\n[truncated: showing lines {}–{} of {}; pass offset+limit to read more]",
            start + 1,
            end,
            total
        );
    }
    if total == 0 {
        out.push_str("(empty file)\n");
    }
    out
}
