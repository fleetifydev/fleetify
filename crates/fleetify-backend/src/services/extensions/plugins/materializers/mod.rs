//! Plugin materializers — write a plugin's per-provider components into
//! each target agent's config home so live sessions discover them.
//!
//! Covers **skills** (universal Agent-Skills format), **commands/prompts**
//! (Claude/OpenCode commands, Codex prompts), and **sub-agents**
//! (Claude/OpenCode/agy `.md`, GitHub Copilot `.agent.md`). MCP servers are
//! handled separately by `mcp_materialize` (one shared registry, fanned out
//! per-bridge at spawn). Hooks land in the `hooks` settings merger.
//!
//! Two correctness rules this module enforces:
//!  1. **Namespaced, regex-valid ids.** Artifacts are named `<plugin>-<name>`
//!     (single hyphen, lowercase) — OpenCode rejects the legacy
//!     `plugin__name` (underscores) AND requires the SKILL.md frontmatter
//!     `name` to equal the directory name, so we rewrite the frontmatter.
//!  2. **Fan-out from a canonical dir.** A plugin need not ship an identical
//!     `.{provider}/skills/` for every agent; if a provider's own dir is
//!     absent we materialize from the first dir the plugin DID ship (skills
//!     are byte-identical across agents).

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::providers;
use crate::services::fs::copy_dir_recursive;

mod commands;
mod rules;
mod skills;
mod subagents;

pub use commands::*;
pub use rules::*;
pub use skills::*;
pub use subagents::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MaterializationResult {
    pub provider: String,
    pub paths: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
}

/// Materialize the installed plugin for one provider. Reads the plugin's
/// `.{provider}/{skills,commands,agents}/` (with a canonical fan-out
/// fallback) and writes namespaced copies into the provider's config home.
/// Returns every path written so uninstall can reverse it.
pub fn materialize(
    plugin_name: &str,
    install_path: &Path,
    provider: &str,
) -> Result<MaterializationResult> {
    materialize_with(plugin_name, install_path, provider, Write::Files)
}

/// The paths `materialize` writes for this install, without writing any.
/// Uninstall and update remove exactly these: matching every entry that
/// merely starts with `<plugin>-` also deleted the user's own skills and
/// commands (`git-workflow` for a plugin named `git`) and other plugins'.
pub fn planned_paths(
    plugin_name: &str,
    install_path: &Path,
    provider: &str,
) -> Result<MaterializationResult> {
    materialize_with(plugin_name, install_path, provider, Write::Nothing)
}

/// Whether a materialization pass copies files or only records the paths.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Write {
    Files,
    Nothing,
}

fn materialize_with(
    plugin_name: &str,
    install_path: &Path,
    provider: &str,
    write: Write,
) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: provider.to_string(),
        ..Default::default()
    };

    // ── Skills ── (universal; fan-out from any provider dir the plugin ships)
    if let Some(dst_root) = providers::skills_dir(provider) {
        if let Some(src) = component_source(install_path, provider, "skills") {
            materialize_skills(plugin_name, &src, &dst_root, write, &mut r)?;
        }
    }

    // ── Commands / prompts ── (only providers with a command surface)
    if let Some(dst) = providers::commands_dir(provider) {
        // Codex stores prompts; everyone else commands. Source is the
        // provider's own dir, else the canonical `.claude/commands`.
        let plugin_sub = if provider == "codex-cli" {
            "prompts"
        } else {
            "commands"
        };
        let vendor = format!(".{}", providers::component_basename(provider));
        let src = plain_dir(install_path, &[&vendor, plugin_sub])
            .or_else(|| plain_dir(install_path, &[".claude", "commands"]));
        if let Some(src) = src {
            materialize_flat(plugin_name, &src, &dst, "md", write, &mut r)?;
        }
    }

    // ── Sub-agents ── (markdown agent file per agent)
    if let Some((dst, ext)) = providers::agents_dir(provider) {
        if let Some(src) = component_source(install_path, provider, "agents") {
            let first = r.paths.len();
            materialize_flat(plugin_name, &src, &dst, ext, write, &mut r)?;
            if provider == "opencode"
                && write == Write::Files
                && makes_opencode_subagents(install_path, &src)
            {
                for p in &r.paths[first..] {
                    let _ = ensure_opencode_subagent(Path::new(p));
                }
            }
        }
    }

    // ── Hooks ── (copy strategies only). The plugin ships provider-native
    // hook files under `.{provider}/hooks/`; we copy them into the agent's
    // standalone hook surface. Hooks are NOT fan-out (each agent's format
    // differs), so we read only the provider's own dir. Merge strategies
    // (Claude settings.json, Kimi config.toml, agy hooks.json) write
    // into a user's live config and are the documented next step — see
    // `docs/MARKETPLACE.md`; no marketplace plugin ships hooks yet.
    let vendor = format!(".{}", providers::component_basename(provider));
    if let Some(hooks_src) = plain_dir(install_path, &[&vendor, "hooks"]) {
        if let Some(home) = providers::provider_home(provider) {
            match providers::hook_strategy(provider) {
                providers::HookStrategy::CopyJsonFile => {
                    copy_ext_files(
                        plugin_name,
                        &hooks_src,
                        &home.join("hooks"),
                        "json",
                        write,
                        &mut r,
                    )?;
                }
                providers::HookStrategy::CopyTsPlugin => {
                    copy_ext_files(
                        plugin_name,
                        &hooks_src,
                        &home.join("plugins"),
                        "ts",
                        write,
                        &mut r,
                    )?;
                }
                providers::HookStrategy::CopyDir => {
                    copy_named_subdirs(
                        plugin_name,
                        &hooks_src,
                        &home.join("hooks"),
                        write,
                        &mut r,
                    )?;
                }
                providers::HookStrategy::MergeJson { .. }
                | providers::HookStrategy::MergeToml { .. }
                | providers::HookStrategy::Unsupported => {}
            }
        }
    }

    Ok(r)
}

/// Reverse a materialization by deleting every path it recorded.
pub fn unmaterialize(result: &MaterializationResult) -> Result<()> {
    for raw in &result.paths {
        let p = Path::new(raw);
        if p.is_dir() {
            let _ = std::fs::remove_dir_all(p);
        } else if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(())
}

/// Refuse to write a Library item's artifact where something already is.
/// An item's own earlier files are removed before it is (re)materialized,
/// so anything still there belongs to the user, another tool or another
/// item: copying over it replaced the user's own skill, and deleting the
/// item later removed their whole directory.
pub fn ensure_vacant(target: &Path) -> Result<()> {
    if std::fs::symlink_metadata(target).is_ok() {
        anyhow::bail!(
            "{} already exists and isn't managed by this Library item; rename the item or move that file first",
            target.display()
        );
    }
    Ok(())
}

/// A plugin component never replaces what is already at its target: the
/// user's own skill or command, another plugin's, or a second component of
/// this plugin whose name collapses to the same id. Such a target is
/// recorded as skipped, and isn't in `paths`, so removing the install later
/// leaves it alone.
fn skip_occupied(target: &Path, r: &mut MaterializationResult) -> bool {
    let taken = ensure_vacant(target).is_err();
    if taken {
        r.skipped.push(target.to_string_lossy().into_owned());
    }
    taken
}

/// Whether the agents an install takes from `src` become OpenCode
/// sub-agents. Agents written for another agent are sub-agents, which
/// OpenCode 2 takes for primary agents unless they say otherwise. An OpenCode
/// plugin's own agents say what they are.
fn makes_opencode_subagents(install_path: &Path, src: &Path) -> bool {
    plain_dir(install_path, &[".opencode", "agents"]).as_deref() != Some(src)
}

/// The OpenCode agent files this install writes as sub-agents
/// ([`ensure_opencode_subagent`]), without writing any.
pub fn opencode_subagent_paths(plugin_name: &str, install_path: &Path) -> Vec<PathBuf> {
    let Some((dst, ext)) = providers::agents_dir("opencode") else {
        return Vec::new();
    };
    let Some(src) = component_source(install_path, "opencode", "agents") else {
        return Vec::new();
    };
    if !makes_opencode_subagents(install_path, &src) {
        return Vec::new();
    }
    let mut r = MaterializationResult::default();
    if materialize_flat(plugin_name, &src, &dst, ext, Write::Nothing, &mut r).is_err() {
        return Vec::new();
    }
    r.paths.into_iter().map(PathBuf::from).collect()
}

// ── component resolution ──────────────────────────────────────────────────

/// `base` joined with `parts` when every step is a real directory, not a
/// symlink: a plugin's component folder that links elsewhere is never read.
fn plain_dir(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut p = base.to_path_buf();
    for part in parts {
        p.push(part);
        if !std::fs::symlink_metadata(&p).ok()?.is_dir() {
            return None;
        }
    }
    Some(p)
}

/// Whether `path` is a symlink or holds one anywhere below it.
fn has_symlink(path: &Path) -> bool {
    walkdir::WalkDir::new(path)
        .follow_links(false)
        .follow_root_links(false)
        .into_iter()
        .any(|e| e.map(|e| e.path_is_symlink()).unwrap_or(true))
}

/// The source dir for `subdir` (e.g. "skills") for `provider`: the provider's
/// own `.{provider}/{subdir}` if present, else the first existing
/// `.{vendor}/{subdir}` across the source vendor folders (canonical fan-out,
/// [`providers::source_vendor_dirs`]). Lets a plugin ship one
/// `.claude/skills/…` and reach every agent.
fn component_source(install_path: &Path, provider: &str, subdir: &str) -> Option<PathBuf> {
    let own = format!(".{}", providers::component_basename(provider));
    plain_dir(install_path, &[&own, subdir]).or_else(|| {
        providers::source_vendor_dirs()
            .into_iter()
            .find_map(|v| plain_dir(install_path, &[&format!(".{v}"), subdir]))
    })
}

#[cfg(test)]
mod tests;
