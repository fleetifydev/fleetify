//! Subagents, as each agent's own agent file (Codex gets TOML).

use super::*;

/// Materialize a library-authored **subagent** into `provider`'s `agents/` dir
/// as `<slug>.<ext>`. `payload_md` is the authored agent file (YAML frontmatter
/// plus a system-prompt body). The `.md`/`.agent.md` providers get the file with
/// `name`=slug + `description` ensured (same helper as skills); **Codex** gets a
/// standalone `.toml` (`name`/`description`/`developer_instructions`). Providers
/// without an agents dir (Kimi/Hermes) are a no-op.
pub fn materialize_subagent_item(
    payload_md: &Path,
    slug: &str,
    provider: &str,
    description: Option<&str>,
) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: provider.to_string(),
        ..Default::default()
    };
    if provider == "codex-cli" {
        let Some(home) = providers::provider_home("codex-cli") else {
            return Ok(r);
        };
        let dir = home.join("agents");
        std::fs::create_dir_all(&dir)?;
        let target = dir.join(format!("{slug}.toml"));
        ensure_vacant(&target)?;
        write_codex_agent(payload_md, slug, description, &target)?;
        r.paths.push(target.to_string_lossy().into_owned());
        return Ok(r);
    }
    let Some((dir, ext)) = providers::agents_dir(provider) else {
        return Ok(r);
    };
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(format!("{slug}.{ext}"));
    ensure_vacant(&target)?;
    std::fs::copy(payload_md, &target)?;
    let _ = rewrite_skill_frontmatter(&target, slug, description);
    if provider == "opencode" {
        let _ = ensure_opencode_subagent(&target);
    }
    r.paths.push(target.to_string_lossy().into_owned());
    Ok(r)
}

/// Mark an OpenCode agent file a sub-agent, unless its frontmatter names a
/// `mode` of its own. OpenCode 2 makes an agent without one a primary agent,
/// one more mode beside build and plan, where OpenCode 1 made it both. A file
/// without frontmatter is left alone. Only an unindented `---` closes the
/// frontmatter and only a root `mode:` key counts: an indented one belongs to
/// a block value such as a multi-line description. Returns whether it
/// rewrote the file. A file written before OpenCode 2 has no `mode`, and
/// the startup pass marks it the same way.
pub fn ensure_opencode_subagent(path: &Path) -> std::io::Result<bool> {
    let content = std::fs::read_to_string(path)?;
    let lines: Vec<&str> = content.lines().collect();
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return Ok(false);
    }
    let Some(close) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.trim_end() == "---")
        .map(|(i, _)| i)
    else {
        return Ok(false);
    };
    if lines[1..close].iter().any(|l| l.starts_with("mode:")) {
        return Ok(false);
    }
    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    out.insert(close, "mode: subagent".to_string());
    let mut s = out.join("\n");
    if content.ends_with('\n') {
        s.push('\n');
    }
    // Replaced whole: a failed write leaves the file as it was.
    crate::services::fs::atomic_file::write(
        path,
        s.as_bytes(),
        crate::services::fs::atomic_file::Access::Inherit,
    )?;
    Ok(true)
}

/// Convert an authored agent markdown (frontmatter `name`/`description` + body)
/// into Codex's TOML agent format. The body becomes `developer_instructions`.
fn write_codex_agent(
    payload_md: &Path,
    slug: &str,
    description: Option<&str>,
    dst: &Path,
) -> Result<()> {
    let content = std::fs::read_to_string(payload_md)?;
    let (_name, fm_desc) = crate::services::agents::provider_inspector::parse_frontmatter(&content);
    let body = strip_frontmatter(&content);
    let desc = description
        .map(str::to_string)
        .or(fm_desc)
        .unwrap_or_default();
    #[derive(serde::Serialize)]
    struct CodexAgent {
        name: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        description: String,
        developer_instructions: String,
    }
    let toml_str = toml::to_string(&CodexAgent {
        name: slug.to_string(),
        description: desc,
        developer_instructions: body,
    })?;
    std::fs::write(dst, toml_str)?;
    Ok(())
}
