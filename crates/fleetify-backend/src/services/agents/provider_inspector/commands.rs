//! Slash commands an agent has, from its command folders.

use super::*;

/// One row from `_scan_md_commands` — a slash command pulled out of
/// `<root>/<namespace>/<name>.md` with optional `description:`
/// frontmatter.
#[derive(Debug, Clone, Serialize)]
pub struct Command {
    pub kind: &'static str, // "command"
    pub provider: &'static str,
    pub name: String,
    pub source_tier: &'static str,
    pub path: String,
    pub namespace: Option<String>,
    pub description: Option<String>,
}

/// Walk a markdown commands directory recursively (one level deep,
/// matching the renderer's `/git:commit` style). Subdirectories become
/// namespaces. `force_namespace` pins every emitted Command to the
/// same namespace string (Codex prompts use this — every entry is
/// `/prompts:<name>`). Faithful with `_scan_md_commands`.
fn scan_md_commands(
    root: &Path,
    provider: &'static str,
    tier: &'static str,
    force_namespace: Option<&'static str>,
) -> Vec<Command> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("md") {
            push_md_command(
                &p,
                provider,
                tier,
                force_namespace.map(String::from),
                &mut out,
            );
        } else if p.is_dir() {
            let ns = force_namespace
                .map(String::from)
                .or_else(|| p.file_name().and_then(|s| s.to_str()).map(String::from));
            if let Ok(sub) = std::fs::read_dir(&p) {
                for sub_entry in sub.flatten() {
                    let sp = sub_entry.path();
                    if sp.is_file() && sp.extension().and_then(|s| s.to_str()) == Some("md") {
                        push_md_command(&sp, provider, tier, ns.clone(), &mut out);
                    }
                }
            }
        }
    }
    out
}

fn push_md_command(
    md_path: &Path,
    provider: &'static str,
    tier: &'static str,
    namespace: Option<String>,
    out: &mut Vec<Command>,
) {
    let text = std::fs::read_to_string(md_path).unwrap_or_default();
    let (_n, desc) = parse_frontmatter(&text);
    let name = md_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    if name.is_empty() {
        return;
    }
    out.push(Command {
        kind: "command",
        provider,
        name,
        source_tier: tier,
        path: md_path.to_string_lossy().into_owned(),
        namespace,
        description: desc,
    });
}

/// Claude commands: `~/.claude/commands/**/*.md` + project equivalent.
pub fn list_claude_commands(home: &Path, project: Option<&Path>) -> Vec<Command> {
    let mut all = scan_md_commands(
        &home.join(".claude").join("commands"),
        "claude-code",
        "user",
        None,
    );
    if let Some(p) = project {
        all.extend(scan_md_commands(
            &p.join(".claude").join("commands"),
            "claude-code",
            "project",
            None,
        ));
    }
    all
}

/// Codex prompts: `~/.codex/prompts/*.md` (flat — no project tier).
/// Always namespaced as `/prompts:<name>` so the renderer can group
/// them under the same "Commands / Prompts" tab as the other tools.
pub fn list_codex_commands(home: &Path) -> Vec<Command> {
    scan_md_commands(
        &home.join(".codex").join("prompts"),
        "codex-cli",
        "user",
        Some("prompts"),
    )
}

/// Provider-aware command/prompt scanner — claude → md commands,
/// codex → md prompts (always namespaced).
pub fn list_commands_for_provider(
    provider: &str,
    home: &Path,
    project: Option<&Path>,
) -> Vec<Command> {
    match provider {
        "claude-code" => list_claude_commands(home, project),
        "codex-cli" => list_codex_commands(home),
        _ => Vec::new(),
    }
}
