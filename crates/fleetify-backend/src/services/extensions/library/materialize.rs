//! Orchestrate materialization of a library item to its target providers,
//! reusing the per-component writers in `services::plugins::materializers`.
//! Returns the `Materialized` records (paths written) to persist on the item;
//! deletion reverses them.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Deserialize;

use super::store;
use super::types::{
    HookMode, HookScope, HookSpec, LibraryItem, LibraryKind, Materialized, RuleFormat, RuleScope,
    RuleSpec,
};
use crate::services::extensions::plugins::hook_merge::{self, HookMergeRecord, NormalizedHook};
use crate::services::extensions::plugins::rule_merge::{self, RuleMergeRecord};
use crate::services::extensions::plugins::{hook_triggers, materializers, providers};

/// Everything a materialization produced: standalone file/dir artifacts
/// (skills/commands/prompts) plus merge-hook reversal records (Claude/Cursor/
/// agy/Kimi). Both are persisted on the item; deletion reverses both.
pub struct MaterializeOutcome {
    pub materialized: Vec<Materialized>,
    pub hook_merge: Vec<HookMergeRecord>,
    /// Reversal records for rules merged as a marked block into a provider's
    /// global rule file (CLAUDE.md / AGENTS.md / …).
    pub rule_merge: Vec<RuleMergeRecord>,
}

/// A legacy hook payload: `{ "event": "...", "matcher": "...", "command": "..." }`
/// (hooks authored before `HookSpec` was persisted on the item).
#[derive(Deserialize)]
struct LegacyHook {
    event: String,
    #[serde(default)]
    matcher: Option<String>,
    command: String,
}

/// Materialize `item`'s `payload` to each target provider. `payload` is the
/// on-disk payload location: a **dir** for skills (the `SKILL.md` + assets),
/// the `.md` **file** for commands/prompts, the `hook.json` **file** for hooks.
/// Prompts are provider-agnostic; templates are not materialized (read from the
/// store by the runtime templates endpoint).
pub fn materialize_item(item: &LibraryItem, payload: &Path) -> Result<MaterializeOutcome> {
    let mut materialized = Vec::new();
    let mut hooks = Vec::new();
    let mut rules = Vec::new();
    // All or nothing: when one provider fails (a config that doesn't parse,
    // a path that is taken), undo what the earlier providers got. Returning
    // the error alone dropped their records, so nothing could remove them.
    if let Err(e) = materialize_into(item, payload, &mut materialized, &mut hooks, &mut rules) {
        unmaterialize_item(&materialized, &hooks, &rules);
        return Err(e);
    }
    Ok(MaterializeOutcome {
        materialized,
        hook_merge: hooks,
        rule_merge: rules,
    })
}

fn materialize_into(
    item: &LibraryItem,
    payload: &Path,
    materialized: &mut Vec<Materialized>,
    hooks: &mut Vec<HookMergeRecord>,
    rules: &mut Vec<RuleMergeRecord>,
) -> Result<()> {
    match item.kind {
        LibraryKind::Prompt => {
            let r = materializers::materialize_prompt_item(payload, &item.slug)?;
            push_paths(materialized, &r.provider, r.paths);
        }
        LibraryKind::Skill => {
            // `description` is injected into SKILL.md frontmatter so the
            // materialized skill is valid against the Agent-Skills open
            // standard (Codex/OpenCode/Copilot require name + description).
            let desc = item.description.as_deref();
            for provider in &item.providers {
                let r = materializers::materialize_skill_item(payload, &item.slug, provider, desc)?;
                push_paths(materialized, provider, r.paths);
            }
            // Also write the shared ~/.agents/skills/ copy (the interoperable
            // open-standard location read by Codex, Gemini, Copilot, Cursor and
            // Kimi) so the skill is discoverable cross-tool.
            let shared = materializers::materialize_skill_shared(payload, &item.slug, desc)?;
            push_paths(materialized, &shared.provider, shared.paths);
        }
        LibraryKind::Hook => match &item.hook_spec {
            Some(spec) => materialize_hook_spec(item, spec, materialized, hooks)?,
            None => {
                // Legacy hooks: the hook.json payload holds {event,matcher,command}.
                let legacy: LegacyHook = serde_json::from_str(&std::fs::read_to_string(payload)?)?;
                for provider in &item.providers {
                    let nh = NormalizedHook {
                        event: &legacy.event,
                        matcher: legacy.matcher.as_deref(),
                        command: &legacy.command,
                    };
                    if let Some(rec) = hook_merge::materialize_hook_item(provider, &nh)? {
                        hooks.push(rec);
                    }
                }
            }
        },
        LibraryKind::Subagent => {
            // A delegate agent file per selected provider's `agents/` dir
            // (Codex gets a `.toml`); name + description ensured.
            let desc = item.description.as_deref();
            for provider in &item.providers {
                let r =
                    materializers::materialize_subagent_item(payload, &item.slug, provider, desc)?;
                push_paths(materialized, provider, r.paths);
            }
        }
        LibraryKind::Rule => {
            // Dispatch by the rule's format/scope (rule_spec). A legacy rule
            // (rule_spec == None) defaults to a global "general" markdown merge.
            let desc = item.description.as_deref();
            let body = std::fs::read_to_string(payload)?;
            let spec = item.rule_spec.clone().unwrap_or_default();
            match spec.format {
                RuleFormat::General => {
                    // Markdown merge into each provider's rule file (home or folder).
                    for provider in &item.providers {
                        if let Some(rec) = merge_general_rule(provider, &item.slug, &body, &spec)? {
                            rules.push(rec);
                        }
                    }
                }
                RuleFormat::Cursor => {
                    // Standalone `.mdc` with rule-type frontmatter.
                    if let Some(dir) = cursor_rules_dir_for(&spec) {
                        if let Some(folder) = folder_path(&spec) {
                            inside_folder(&folder, &dir.join(format!("{}.mdc", item.slug)))?;
                        }
                        let rule_type = spec.cursor_rule_type.unwrap_or_default();
                        let r = materializers::materialize_rule_cursor(
                            &dir,
                            &item.slug,
                            rule_type,
                            desc,
                            spec.globs.as_deref(),
                            &body,
                        )?;
                        push_paths(materialized, &r.provider, r.paths);
                    }
                }
                RuleFormat::Copilot => {
                    // With globs + a folder → a `.github/instructions/*` path file
                    // (applyTo + description frontmatter); otherwise a plain merge
                    // into `copilot-instructions.md` (the description, when given,
                    // is prepended to the merged block since that file has no
                    // frontmatter).
                    let globs = spec.globs.as_deref().filter(|g| !g.trim().is_empty());
                    match (globs, folder_path(&spec)) {
                        (Some(globs), Some(folder)) => {
                            let github = folder.join(".github");
                            let file = github
                                .join("instructions")
                                .join(format!("{}.instructions.md", item.slug));
                            inside_folder(&folder, &file)?;
                            let r = materializers::materialize_rule_copilot_instructions(
                                &github, &item.slug, globs, desc, &body,
                            )?;
                            push_paths(materialized, &r.provider, r.paths);
                        }
                        _ => {
                            let merged = prepend_description(desc, &body);
                            if let Some(rec) =
                                merge_general_rule("github-copilot", &item.slug, &merged, &spec)?
                            {
                                rules.push(rec);
                            }
                        }
                    }
                }
            }
        }
        // Templates are app-level metadata, surfaced via runtime templates.
        LibraryKind::Template => {}
    }
    Ok(())
}

/// Reverse a materialization: delete standalone artifacts, un-merge hooks, and
/// strip merged rule blocks.
pub fn unmaterialize_item(
    materialized: &[Materialized],
    hook_records: &[HookMergeRecord],
    rule_records: &[RuleMergeRecord],
) {
    for m in materialized {
        let p = Path::new(&m.path);
        if p.is_dir() {
            let _ = std::fs::remove_dir_all(p);
        } else if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
    for rec in hook_records {
        let _ = hook_merge::unmaterialize_hook(rec);
    }
    for rec in rule_records {
        rule_merge::unmaterialize_rule(rec);
    }
}

/// The project folder for a folder-scoped hook, or `None` for global scope.
fn hook_folder(spec: &HookSpec) -> Option<PathBuf> {
    if spec.scope == HookScope::Folder {
        spec.folder
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(PathBuf::from)
    } else {
        None
    }
}

/// Copy `src` → `dest`, creating parent dirs.
fn copy_into(src: &Path, dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(src, dest)?;
    Ok(())
}

/// Materialize a `HookSpec` to each target provider, dispatching by mode.
fn materialize_hook_spec(
    item: &LibraryItem,
    spec: &HookSpec,
    materialized: &mut Vec<Materialized>,
    hooks: &mut Vec<HookMergeRecord>,
) -> Result<()> {
    let item_dir = store::item_dir(&item.id);
    let folder = hook_folder(spec);
    match spec.mode {
        HookMode::Plugin => {
            for provider in &item.providers {
                if provider != "opencode" {
                    continue;
                }
                let Some(handler) = &spec.handler_file else {
                    continue;
                };
                let Some(dir) = providers::opencode_plugin_dir(folder.as_deref()) else {
                    continue;
                };
                let dest = dir.join(format!("{}.ts", item.slug));
                materializers::ensure_vacant(&dest)?;
                copy_into(&item_dir.join(handler), &dest)?;
                materialized.push(Materialized {
                    provider: provider.clone(),
                    path: dest.to_string_lossy().into_owned(),
                });
            }
        }
        HookMode::Gateway => {
            for provider in &item.providers {
                if provider != "hermes-agent" {
                    continue;
                }
                let Some(handler) = &spec.handler_file else {
                    continue;
                };
                if spec.events.is_empty() {
                    continue;
                }
                let Some(home) = providers::provider_home("hermes-agent") else {
                    continue;
                };
                let dir = home.join("hooks").join(&item.slug);
                materializers::ensure_vacant(&dir)?;
                std::fs::create_dir_all(&dir)?;
                std::fs::write(
                    dir.join("HOOK.yaml"),
                    gateway_manifest(&item.slug, item.description.as_deref(), &spec.events),
                )?;
                std::fs::copy(item_dir.join(handler), dir.join("handler.py"))?;
                materialized.push(Materialized {
                    provider: provider.clone(),
                    path: dir.to_string_lossy().into_owned(),
                });
            }
        }
        HookMode::Command => {
            let Some(trigger) = spec.trigger.as_deref() else {
                return Ok(());
            };
            for provider in &item.providers {
                let Some(native) = hook_triggers::native_event(trigger, provider) else {
                    continue;
                };
                // Resolve the command, copying the handler (if any) into the
                // provider's hooks dir and substituting ${file} with its path.
                let command = match &spec.handler_file {
                    Some(handler) => {
                        let Some(hdir) = providers::hooks_dir(provider, folder.as_deref()) else {
                            continue;
                        };
                        materializers::ensure_vacant(&hdir.join(&item.slug))?;
                        let dest = hdir.join(&item.slug).join(handler);
                        copy_into(&item_dir.join(handler), &dest)?;
                        materialized.push(Materialized {
                            provider: provider.clone(),
                            path: hdir.join(&item.slug).to_string_lossy().into_owned(),
                        });
                        spec.command
                            .clone()
                            .unwrap_or_default()
                            .replace("${file}", &dest.to_string_lossy())
                    }
                    None => spec.command.clone().unwrap_or_default(),
                };
                if command.trim().is_empty() {
                    continue;
                }
                if provider == "github-copilot" {
                    if let Some(path) = write_copilot_hook(
                        &item.slug,
                        native,
                        spec.matcher.as_deref(),
                        &command,
                        spec.timeout,
                        folder.as_deref(),
                    )? {
                        materialized.push(Materialized {
                            provider: provider.clone(),
                            path,
                        });
                    }
                } else {
                    let nh = NormalizedHook {
                        event: native,
                        matcher: spec.matcher.as_deref(),
                        command: &command,
                    };
                    if let Some(rec) =
                        hook_merge::materialize_hook_item_at(provider, &nh, folder.as_deref())?
                    {
                        hooks.push(rec);
                    }
                }
            }
        }
    }
    Ok(())
}

/// The Hermes gateway `HOOK.yaml` manifest (generated, not parsed).
fn gateway_manifest(slug: &str, description: Option<&str>, events: &[String]) -> String {
    let mut s = format!("name: {slug}\n");
    if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
        s.push_str(&format!("description: {d}\n"));
    }
    s.push_str("events:\n");
    for e in events {
        s.push_str(&format!("  - {e}\n"));
    }
    s
}

/// Write a GitHub Copilot standalone hook file (`<slug>.json`). Global ⇒
/// `~/.copilot/hooks/`; folder ⇒ `<folder>/.github/hooks/`. Fleetify owns the
/// file (one per item), so this overwrites and is reversed by deleting it.
fn write_copilot_hook(
    slug: &str,
    event: &str,
    matcher: Option<&str>,
    command: &str,
    timeout: Option<u32>,
    folder: Option<&Path>,
) -> Result<Option<String>> {
    let Some(dir) = providers::copilot_hooks_dir(folder) else {
        return Ok(None);
    };
    std::fs::create_dir_all(&dir)?;
    let mut handler = serde_json::Map::new();
    handler.insert("type".into(), serde_json::json!("command"));
    handler.insert("command".into(), serde_json::json!(command));
    if let Some(m) = matcher.filter(|m| !m.is_empty()) {
        handler.insert("matcher".into(), serde_json::json!(m));
    }
    if let Some(t) = timeout {
        handler.insert("timeoutSec".into(), serde_json::json!(t));
    }
    let doc = serde_json::json!({
        "version": 1,
        "hooks": { event: [serde_json::Value::Object(handler)] }
    });
    let file = dir.join(format!("{slug}.json"));
    materializers::ensure_vacant(&file)?;
    std::fs::write(&file, serde_json::to_string_pretty(&doc)?)?;
    Ok(Some(file.to_string_lossy().into_owned()))
}

fn push_paths(out: &mut Vec<Materialized>, provider: &str, paths: Vec<String>) {
    for path in paths {
        out.push(Materialized {
            provider: provider.to_string(),
            path,
        });
    }
}

/// Refuse `target`, a file a folder-scoped rule writes, unless it resolves
/// inside `folder`: a rule file, `.cursor` or `.github` there that is a
/// symlink to somewhere else (or a dangling one) is not written through.
/// One that points elsewhere inside the folder is fine.
fn inside_folder(folder: &Path, target: &Path) -> Result<()> {
    let outside = || {
        anyhow::anyhow!(
            "{} resolves outside {}; Fleetify writes nothing there",
            target.display(),
            folder.display()
        )
    };
    crate::agentic::Workspace::new(folder)
        .map_err(|_| outside())?
        .resolve(&target.to_string_lossy())
        .map(|_| ())
        .map_err(|_| outside())
}

/// The folder a folder-scoped rule writes into, or `None` for global scope.
fn folder_path(spec: &RuleSpec) -> Option<PathBuf> {
    if spec.scope == RuleScope::Folder {
        spec.folder
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(PathBuf::from)
    } else {
        None
    }
}

/// Merge a general/markdown (or Copilot-plain) rule block into the provider's
/// rule file — the chosen folder's file for folder scope, else the home file.
fn merge_general_rule(
    provider: &str,
    slug: &str,
    body: &str,
    spec: &RuleSpec,
) -> Result<Option<RuleMergeRecord>> {
    match folder_path(spec) {
        Some(folder) => match rule_merge::project_rule_file(provider, &folder) {
            Some(file) => {
                inside_folder(&folder, &file)?;
                Ok(Some(rule_merge::write_block(provider, slug, body, &file)?))
            }
            None => Ok(None),
        },
        None => rule_merge::materialize_rule(provider, slug, body),
    }
}

/// The `.cursor/rules/` directory for a rule's scope — the chosen folder's for
/// folder scope, else the user-home `~/.cursor/rules/`.
fn cursor_rules_dir_for(spec: &RuleSpec) -> Option<PathBuf> {
    match folder_path(spec) {
        Some(folder) => Some(folder.join(".cursor").join("rules")),
        None => providers::cursor_rules_dir(),
    }
}

/// Prepend a non-empty `description` as a leading paragraph to a rule body —
/// used for the plain `copilot-instructions.md` merge, which has no frontmatter
/// slot for it.
fn prepend_description(description: Option<&str>, body: &str) -> String {
    match description.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => format!("{d}\n\n{body}"),
        None => body.to_string(),
    }
}

#[cfg(test)]
mod tests;
