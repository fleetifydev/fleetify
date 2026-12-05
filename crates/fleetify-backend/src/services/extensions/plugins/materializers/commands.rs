//! Commands and prompts: flat files copied into an agent's command folder.

use super::*;

// ── library-authored single items ──────────────────────────────────────────
// Unlike plugin materialization, the bare `slug` IS the on-disk id (no
// `<plugin>-` namespacing) and the payload path is passed explicitly — the
// store layout is the library service's concern, not this module's. Cleanup
// reuses `unmaterialize` (deletes every recorded path).

/// Materialize a single library-authored prompt. Fleetify-native prompts are
/// provider-agnostic: one shared `~/.fleetify/prompts/<slug>.md` available to
/// every agent. `payload_md` is the authored prompt body file.
pub fn materialize_prompt_item(payload_md: &Path, slug: &str) -> Result<MaterializationResult> {
    let mut r = MaterializationResult {
        provider: "fleetify".to_string(),
        ..Default::default()
    };
    let dst_dir = fleetify_core::fleetify_home().join("prompts");
    std::fs::create_dir_all(&dst_dir)?;
    let target = dst_dir.join(format!("{slug}.md"));
    ensure_vacant(&target)?;
    std::fs::copy(payload_md, &target)?;
    r.paths.push(target.to_string_lossy().into_owned());
    Ok(r)
}

// ── flat markdown (commands / prompts / agents) ────────────────────────────

/// Copy every `*.md` in `src` to `<dst>/<plugin>-<stem>.<ext>` (flattened,
/// namespaced). `ext` is "md" for commands/prompts/most agents, "agent.md"
/// for GitHub Copilot agents.
pub(super) fn materialize_flat(
    plugin: &str,
    src: &Path,
    dst: &Path,
    ext: &str,
    write: Write,
    r: &mut MaterializationResult,
) -> Result<()> {
    if write == Write::Files {
        std::fs::create_dir_all(dst)?;
    }
    for ent in std::fs::read_dir(src)? {
        let ent = ent?;
        let from = ent.path();
        // `file_type` doesn't follow a symlink: a linked file isn't copied.
        if !ent.file_type()?.is_file() {
            continue;
        }
        if from.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let stem = from
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if stem.is_empty() {
            continue;
        }
        let id = providers::namespaced_id(plugin, &stem);
        let target = dst.join(format!("{id}.{ext}"));
        if write == Write::Files {
            if skip_occupied(&target, r) {
                continue;
            }
            std::fs::copy(&from, &target)?;
        }
        r.paths.push(target.to_string_lossy().into_owned());
    }
    Ok(())
}

/// Copy every `*.<ext>` in `src` to `<dst>/<plugin>-<stem>.<ext>` (used for
/// standalone hook files: Copilot `.json`, OpenCode `.ts`).
pub(super) fn copy_ext_files(
    plugin: &str,
    src: &Path,
    dst: &Path,
    ext: &str,
    write: Write,
    r: &mut MaterializationResult,
) -> Result<()> {
    if write == Write::Files {
        std::fs::create_dir_all(dst)?;
    }
    for ent in std::fs::read_dir(src)? {
        let ent = ent?;
        let from = ent.path();
        if !ent.file_type()?.is_file() || from.extension().and_then(|e| e.to_str()) != Some(ext) {
            continue;
        }
        let Some(stem) = from.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let id = providers::namespaced_id(plugin, stem);
        let target = dst.join(format!("{id}.{ext}"));
        if write == Write::Files {
            if skip_occupied(&target, r) {
                continue;
            }
            std::fs::copy(&from, &target)?;
        }
        r.paths.push(target.to_string_lossy().into_owned());
    }
    Ok(())
}

/// Copy every subdirectory of `src` to `<dst>/<plugin>-<name>/` (used for
/// Hermes hooks, each a `<name>/HOOK.yaml` + `handler.py` dir).
pub(super) fn copy_named_subdirs(
    plugin: &str,
    src: &Path,
    dst: &Path,
    write: Write,
    r: &mut MaterializationResult,
) -> Result<()> {
    if write == Write::Files {
        std::fs::create_dir_all(dst)?;
    }
    for ent in std::fs::read_dir(src)? {
        let ent = ent?;
        if !ent.file_type()?.is_dir() || has_symlink(&ent.path()) {
            continue;
        }
        let name = ent.file_name().to_string_lossy().to_string();
        let id = providers::namespaced_id(plugin, &name);
        let target = dst.join(&id);
        if write == Write::Files {
            if skip_occupied(&target, r) {
                continue;
            }
            copy_dir_recursive(&ent.path(), &target)?;
        }
        r.paths.push(target.to_string_lossy().into_owned());
    }
    Ok(())
}
