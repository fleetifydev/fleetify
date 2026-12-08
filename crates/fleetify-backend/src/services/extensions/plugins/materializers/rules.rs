//! Rules for agents that read them from a standalone rules file (Copilot).

use super::*;

/// Materialize a GitHub Copilot **path-specific** instructions file at
/// `<github_dir>/instructions/<slug>.instructions.md` with an `applyTo` glob
/// header (and an optional `description`). Used when a Copilot rule carries
/// globs (folder scope only — `applyTo` is repo-relative). Recorded in
/// `materialized`, removed on delete.
pub fn materialize_rule_copilot_instructions(
    github_dir: &Path,
    slug: &str,
    apply_to: &str,
    description: Option<&str>,
    authored: &str,
) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: "github-copilot".to_string(),
        ..Default::default()
    };
    let dir = github_dir.join("instructions");
    std::fs::create_dir_all(&dir)?;
    let body = strip_frontmatter(authored);
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut fm = format!("---\napplyTo: \"{}\"\n", apply_to.trim());
    if let Some(d) = description.filter(|d| !d.trim().is_empty()) {
        fm.push_str(&format!("description: {}\n", one_line(d)));
    }
    fm.push_str("---");
    let content = format!("{fm}\n\n{}\n", body.trim_end());
    let target = dir.join(format!("{slug}.instructions.md"));
    ensure_vacant(&target)?;
    std::fs::write(&target, content)?;
    r.paths.push(target.to_string_lossy().into_owned());
    Ok(r)
}

/// Return the body after a leading `--- … ---` YAML frontmatter block, or the
/// whole text if there is none.
pub(super) fn strip_frontmatter(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let after = &rest[end + "\n---".len()..];
            return after.trim_start_matches(['\r', '\n']).to_string();
        }
    }
    text.to_string()
}
