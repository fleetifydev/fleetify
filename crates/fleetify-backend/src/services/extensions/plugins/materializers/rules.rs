//! Rules for agents that read them from a rules file (Cursor, Copilot).

use super::*;

/// Materialize a library-authored **Cursor rule** as a standalone `.mdc` in
/// `rules_dir` (a `<base>/.cursor/rules/` directory — home or a project folder).
/// The frontmatter is built from the Cursor rule type per cursor.com/docs/rules:
/// Always ⇒ `alwaysApply: true`; Apply Intelligently ⇒ `description:`; Apply to
/// Specific Files ⇒ `globs:`; Manual ⇒ neither. `authored` is the rule body (any
/// leading frontmatter is stripped). Recorded in `materialized`, removed on delete.
pub fn materialize_rule_cursor(
    rules_dir: &Path,
    slug: &str,
    rule_type: CursorRuleType,
    description: Option<&str>,
    globs: Option<&str>,
    authored: &str,
) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: "cursor-cli".to_string(),
        ..Default::default()
    };
    std::fs::create_dir_all(rules_dir)?;
    let body = strip_frontmatter(authored);
    let mdc = format!(
        "{}\n\n{}\n",
        cursor_frontmatter(rule_type, description, globs),
        body.trim_end()
    );
    let target = rules_dir.join(format!("{slug}.mdc"));
    ensure_vacant(&target)?;
    std::fs::write(&target, mdc)?;
    r.paths.push(target.to_string_lossy().into_owned());
    Ok(r)
}

/// Build the `--- … ---` frontmatter for a Cursor `.mdc` from its rule type.
/// `description` is written (when provided) for **every** rule type — Cursor
/// only consults it for "Apply Intelligently", but it documents the rule on the
/// others. `globs`/`alwaysApply` follow the type per cursor.com/docs/rules.
fn cursor_frontmatter(
    rule_type: CursorRuleType,
    description: Option<&str>,
    globs: Option<&str>,
) -> String {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut fm = String::from("---\n");
    if let Some(d) = description.filter(|d| !d.trim().is_empty()) {
        fm.push_str(&format!("description: {}\n", one_line(d)));
    }
    match rule_type {
        CursorRuleType::Always => fm.push_str("alwaysApply: true\n"),
        CursorRuleType::Specific => {
            if let Some(g) = globs.filter(|g| !g.trim().is_empty()) {
                fm.push_str(&format!("globs: {}\n", g.trim()));
            }
            fm.push_str("alwaysApply: false\n");
        }
        CursorRuleType::Intelligent | CursorRuleType::Manual => {
            fm.push_str("alwaysApply: false\n");
        }
    }
    fm.push_str("---");
    fm
}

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
