//! Skills: a plugin's skill folders and a library skill, with the name and
//! description rewritten into the frontmatter where an agent needs it.

use super::*;

/// Materialize a single library-authored skill into `provider`'s skills dir
/// as `<home>/skills/<slug>/`. `payload_dir` IS the skill directory (contains
/// `SKILL.md` + any assets). Returns `Ok` with no path written if the provider
/// has no skills home (never happens for the 9 component providers).
pub fn materialize_skill_item(
    payload_dir: &Path,
    slug: &str,
    provider: &str,
    description: Option<&str>,
) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: provider.to_string(),
        ..Default::default()
    };
    let Some(skills_root) = providers::skills_dir(provider) else {
        return Ok(r);
    };
    let target = skills_root.join(slug);
    ensure_vacant(&target)?;
    copy_dir_recursive(payload_dir, &target)?;
    let _ = rewrite_skill_frontmatter(&target.join("SKILL.md"), slug, description);
    r.paths.push(target.to_string_lossy().into_owned());
    Ok(r)
}

/// Write a library-authored skill to the shared `~/.agents/skills/<slug>/`
/// open-standard location read by Codex, Copilot, Cursor and Kimi, so
/// the skill is discoverable cross-tool regardless of which providers were
/// selected. Recorded under the synthetic provider id `"agents"` so deletion
/// reverses it like any other artifact.
pub fn materialize_skill_shared(
    payload_dir: &Path,
    slug: &str,
    description: Option<&str>,
) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: "agents".to_string(),
        ..Default::default()
    };
    let Some(root) = providers::agents_skills_dir() else {
        return Ok(r);
    };
    let target = root.join(slug);
    ensure_vacant(&target)?;
    copy_dir_recursive(payload_dir, &target)?;
    let _ = rewrite_skill_frontmatter(&target.join("SKILL.md"), slug, description);
    r.paths.push(target.to_string_lossy().into_owned());
    Ok(r)
}

// ── skills ────────────────────────────────────────────────────────────────

pub(super) fn materialize_skills(
    plugin: &str,
    src_root: &Path,
    dst_root: &Path,
    write: Write,
    r: &mut MaterializationResult,
) -> Result<()> {
    if write == Write::Files {
        std::fs::create_dir_all(dst_root)?;
    }
    for ent in std::fs::read_dir(src_root)? {
        let ent = ent?;
        if !ent.file_type()?.is_dir() {
            continue;
        }
        let src = ent.path();
        // A symlink anywhere in the skill would copy what it points at.
        // A skill MUST carry a SKILL.md; skip-and-record otherwise so one
        // malformed skill doesn't abort the whole materialization.
        if has_symlink(&src) || !src.join("SKILL.md").is_file() {
            r.skipped.push(src.to_string_lossy().into_owned());
            continue;
        }
        let skill = ent.file_name().to_string_lossy().to_string();
        let id = providers::namespaced_id(plugin, &skill);
        let target = dst_root.join(&id);
        if write == Write::Files {
            if skip_occupied(&target, r) {
                continue;
            }
            copy_dir_recursive(&src, &target)?;
            // Rewrite SKILL.md `name` to equal the dir id — OpenCode/Cursor
            // require name == directory and forbid underscores.
            let _ = rewrite_skill_name(&target.join("SKILL.md"), &id);
        }
        r.paths.push(target.to_string_lossy().into_owned());
    }
    Ok(())
}

/// Set (or insert) the YAML frontmatter `name:` of a SKILL.md to `new_name`,
/// preserving the rest. Handles: existing `name` line (replace, keep
/// indent), frontmatter without `name` (insert), and no frontmatter at all
/// (prepend a minimal block).
pub(super) fn set_frontmatter_name(content: &str, new_name: &str) -> String {
    let name_line = format!("name: {new_name}");
    let lines: Vec<&str> = content.lines().collect();
    let has_fm = lines.first().map(|l| l.trim()) == Some("---");
    let close = if has_fm {
        lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, l)| l.trim() == "---")
            .map(|(i, _)| i)
    } else {
        None
    };
    let Some(close) = close else {
        return format!("---\n{name_line}\n---\n\n{content}");
    };
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 1);
    let mut replaced = false;
    for (i, l) in lines.iter().enumerate() {
        if i >= 1 && i < close && !replaced && l.trim_start().starts_with("name:") {
            let indent = &l[..l.len() - l.trim_start().len()];
            out.push(format!("{indent}{name_line}"));
            replaced = true;
        } else {
            out.push((*l).to_string());
        }
    }
    if !replaced {
        out.insert(1, name_line);
    }
    let mut s = out.join("\n");
    if content.ends_with('\n') {
        s.push('\n');
    }
    s
}

fn rewrite_skill_name(skill_md: &Path, new_name: &str) -> std::io::Result<()> {
    let content = std::fs::read_to_string(skill_md)?;
    std::fs::write(skill_md, set_frontmatter_name(&content, new_name))
}

/// Like `set_frontmatter_name` but also guarantees a `description:` line — the
/// Agent-Skills open standard requires both `name` and `description`, and
/// Codex/OpenCode/Copilot reject a skill without a description. A description
/// already authored in the SKILL.md is kept; the library item's description is
/// only injected when none is present.
fn set_frontmatter_name_desc(content: &str, name: &str, description: Option<&str>) -> String {
    let withname = set_frontmatter_name(content, name);
    let Some(desc) = description.map(str::trim).filter(|d| !d.is_empty()) else {
        return withname;
    };
    let lines: Vec<&str> = withname.lines().collect();
    let Some(close) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.trim() == "---")
        .map(|(i, _)| i)
    else {
        return withname;
    };
    // Keep a user-authored description if the frontmatter already has one.
    if lines[1..close]
        .iter()
        .any(|l| l.trim_start().starts_with("description:"))
    {
        return withname;
    }
    // Collapse to a one-line YAML scalar, capped at the 1024-char limit.
    let mut one_line = desc.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > 1024 {
        one_line = one_line.chars().take(1024).collect();
    }
    let after_name = lines[1..close]
        .iter()
        .position(|l| l.trim_start().starts_with("name:"))
        .map(|p| p + 2) // +1 for the skipped open fence, +1 to land after `name:`
        .unwrap_or(1);
    let mut out: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
    out.insert(after_name, format!("description: {one_line}"));
    let mut s = out.join("\n");
    if withname.ends_with('\n') {
        s.push('\n');
    }
    s
}

pub(super) fn rewrite_skill_frontmatter(
    skill_md: &Path,
    name: &str,
    description: Option<&str>,
) -> std::io::Result<()> {
    let content = std::fs::read_to_string(skill_md)?;
    std::fs::write(
        skill_md,
        set_frontmatter_name_desc(&content, name, description),
    )
}
