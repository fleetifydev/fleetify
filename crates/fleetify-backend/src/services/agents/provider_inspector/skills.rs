//! Skills an agent has, from its skill folders.

use super::*;

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub kind: &'static str, // "skill"
    pub provider: String,
    pub name: String,
    pub source_tier: &'static str, // "user" | "project"
    pub path: String,
    pub description: Option<String>,
}

/// Pull `name:` / `description:` out of a `--- ... ---` YAML frontmatter.
/// Returns `(None, None)` when the file has no frontmatter at all.
pub fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    if !text.starts_with("---") {
        return (None, None);
    }
    let body = &text[3..];
    let Some(end) = body.find("\n---") else {
        return (None, None);
    };
    let yaml = &body[..end];
    let mut name = None;
    let mut desc = None;
    for line in yaml.lines() {
        let trimmed = line.trim();
        if let Some(v) = trimmed.strip_prefix("name:") {
            name = Some(strip_quotes(v));
        } else if let Some(v) = trimmed.strip_prefix("description:") {
            desc = Some(strip_quotes(v));
        }
    }
    (name, desc)
}

fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    let t = t.trim_start_matches('"').trim_end_matches('"');
    t.trim_start_matches('\'')
        .trim_end_matches('\'')
        .to_string()
}

pub(super) fn scan_root(root: &Path, provider: &str, tier: &'static str) -> Vec<Skill> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();

    let mut out = Vec::new();
    for child in entries {
        if !child.is_dir() {
            continue;
        }
        let skill_md = child.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&skill_md).unwrap_or_default();
        let (fm_name, desc) = parse_frontmatter(&text);
        let dir_name = child
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        out.push(Skill {
            kind: "skill",
            provider: provider.to_string(),
            name: fm_name.unwrap_or(dir_name),
            source_tier: tier,
            path: child.to_string_lossy().to_string(),
            description: desc,
        });
    }
    out
}

/// Per-provider skill directory matrix. Faithful with `_skill_roots`.
/// `provider` is "claude-code" | "codex-cli"; unknown values yield
/// an empty matrix.
fn skill_roots(
    provider: &str,
    home: &Path,
    project: Option<&Path>,
) -> Vec<(PathBuf, &'static str)> {
    let mut roots: Vec<(PathBuf, &'static str)> = Vec::new();
    match provider {
        "claude-code" => {
            roots.push((home.join(".claude").join("skills"), "user"));
            if let Some(p) = project {
                roots.push((p.join(".claude").join("skills"), "project"));
            }
        }
        "codex-cli" => {
            roots.push((home.join(".agents").join("skills"), "user"));
            roots.push((home.join(".codex").join("skills"), "user"));
            roots.push((PathBuf::from("/etc/codex/skills"), "system"));
            if let Some(p) = project {
                roots.push((p.join(".agents").join("skills"), "project"));
                roots.push((p.join(".codex").join("skills"), "project"));
            }
        }
        _ => {}
    }
    roots
}

/// Provider-aware skill scanner — drops in for the renderer's
/// /skills tab regardless of `session.tool`. Returns an empty list
/// for unknown providers (parity with Python returning [] in that
/// branch).
pub fn list_skills_for_provider(provider: &str, home: &Path, project: Option<&Path>) -> Vec<Skill> {
    let mut all: Vec<Skill> = Vec::new();
    for (root, tier) in skill_roots(provider, home, project) {
        all.extend(scan_root(&root, provider, tier));
    }
    all
}
