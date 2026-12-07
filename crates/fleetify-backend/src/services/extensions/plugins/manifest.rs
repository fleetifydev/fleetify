//! ManifestParser — disk → typed manifest with cross-checks against
//! actual files. Faithful subset of `services/plugins/manifest.py`.
//!
//! Plugin layout is provider-folder based: per-provider components
//! under `<plugin>/.<provider>/` (one of `.claude`, `.gemini`,
//! `.codex`). Cross-cutting components (`mcp.json`, `templates/`,
//! `workflows/`) live at the plugin root. Root-level `skills/`,
//! `commands/`, `prompts/`, `hooks/` directories are REJECTED — they
//! belonged to the pre-materializer layout and would silently shadow
//! the per-provider versions.

use std::path::Path;

use super::types::{
    derive_provides, is_known_provider, is_valid_name, is_valid_semver, PluginManifest,
};

pub const PLUGIN_PATH: &str = ".fleetify-plugin/plugin.json";
pub const MARKETPLACE_PATH: &str = "marketplace.json";

/// Provider directory names that must be checked when present. Aliased to
/// the materializer's component-provider registry so the two never drift.
pub const PROVIDERS: &[&str] = super::providers::COMPONENT_PROVIDERS;

/// Root-level directory names from the legacy layout that must NOT
/// appear in a current plugin (rejecting them at parse time keeps
/// plugins from getting half-materialized).
pub const LEGACY_ROOT_DIRS: &[&str] = &["skills", "commands", "prompts", "hooks"];

#[derive(Debug, Clone)]
pub struct ManifestIssue {
    pub field: String,
    pub message: String,
}

#[derive(Debug)]
pub struct ManifestInvalid {
    pub message: String,
    pub issues: Vec<ManifestIssue>,
}

impl std::fmt::Display for ManifestInvalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        for i in &self.issues {
            write!(f, "\n  - {}: {}", i.field, i.message)?;
        }
        Ok(())
    }
}
impl std::error::Error for ManifestInvalid {}

fn invalid(msg: impl Into<String>) -> ManifestInvalid {
    ManifestInvalid {
        message: msg.into(),
        issues: Vec::new(),
    }
}
fn invalid_with(msg: impl Into<String>, issues: Vec<ManifestIssue>) -> ManifestInvalid {
    ManifestInvalid {
        message: msg.into(),
        issues,
    }
}

/// Forget the providers in `m` this build doesn't support: the ids it
/// doesn't know in `providers` (one Fleetify no longer supports, which
/// published plugins still list, `cursor-cli`, or one a newer Fleetify
/// added), and a retired provider's counts in `declares`. Nothing here can
/// install for them. Returns the ids taken out of `providers`.
pub fn retain_supported_providers(m: &mut PluginManifest) -> Vec<String> {
    let (known, unknown): (Vec<String>, Vec<String>) = std::mem::take(&mut m.providers)
        .into_iter()
        .partition(|p| is_known_provider(p));
    m.providers = known;
    m.declares
        .providers
        .retain(|p, _| !super::providers::is_retired(p));
    unknown
}

/// This build's version: what a plugin's `min_fleetify_version` is
/// compared with.
pub const FLEETIFY_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `Some(min)` when `m` needs a newer Fleetify than this build (its
/// `min_fleetify_version` is above [`FLEETIFY_VERSION`]). Versions compare by
/// `X.Y.Z`; a prerelease or build suffix is ignored.
///
/// A development build never does: it runs the next version's code under
/// the last release's number, so plugins made for that next version can be
/// tried before it ships.
pub fn needs_newer_fleetify(m: &PluginManifest) -> Option<String> {
    if cfg!(debug_assertions) && !cfg!(test) {
        return None;
    }
    let min = m.min_fleetify_version.as_deref()?;
    let parts = |v: &str| -> Option<(u64, u64, u64)> {
        let core = v.split(['-', '+']).next()?;
        let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
        Some((it.next()??, it.next()??, it.next()??))
    };
    match (parts(min), parts(FLEETIFY_VERSION)) {
        (Some(need), Some(have)) if need > have => Some(min.to_string()),
        _ => None,
    }
}

/// What a manifest is parsed for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// A plugin about to be installed or updated: it must target one of
    /// this build's providers.
    Install,
    /// A plugin already installed: see [`parse_installed`].
    Installed,
}

/// Parse `<dir>/.fleetify-plugin/plugin.json` into a typed manifest
/// with regex-validated name + version, keeping only the providers this
/// build knows (at least one), then auto-derive `provides` from `declares`
/// when it's missing. For a plugin about to be installed or updated.
pub fn parse_plugin(dir: &Path) -> Result<PluginManifest, ManifestInvalid> {
    parse(dir, Purpose::Install)
}

/// An installed plugin's manifest: as [`parse_plugin`], except that one left
/// with none of this build's providers (it targeted only a retired one,
/// `cursor-cli`) still loads, with no providers. It stays listed, can be
/// turned off and removed, and its MCP servers stay its own; nothing is
/// written for it in any agent's home.
pub fn parse_installed(dir: &Path) -> Result<PluginManifest, ManifestInvalid> {
    parse(dir, Purpose::Installed)
}

fn parse(dir: &Path, purpose: Purpose) -> Result<PluginManifest, ManifestInvalid> {
    let path = dir.join(PLUGIN_PATH);
    if !path.is_file() {
        return Err(invalid(format!(
            "{} is not a plugin (no {PLUGIN_PATH})",
            dir.display()
        )));
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| invalid(format!("read {}: {e}", path.display())))?;
    let mut m: PluginManifest = serde_json::from_str(&raw)
        .map_err(|e| invalid(format!("{PLUGIN_PATH}: invalid JSON — {e}")))?;

    // Validators (mirror the @field_validator + @model_validator in
    // PluginManifest exactly).
    let mut issues: Vec<ManifestIssue> = Vec::new();
    if !is_valid_name(&m.name) {
        issues.push(ManifestIssue {
            field: "name".into(),
            message: format!("must match ^[a-z0-9][a-z0-9-]*$, got {:?}", m.name),
        });
    }
    if !is_valid_semver(&m.version) {
        issues.push(ManifestIssue {
            field: "version".into(),
            message: format!("must be semver, got {:?}", m.version),
        });
    }
    if let Some(mfv) = m.min_fleetify_version.as_deref() {
        if !is_valid_semver(mfv) {
            issues.push(ManifestIssue {
                field: "min_fleetify_version".into(),
                message: format!("must be semver, got {mfv:?}"),
            });
        }
    }
    if m.providers.is_empty() {
        issues.push(ManifestIssue {
            field: "providers".into(),
            message: "must be a non-empty array".into(),
        });
    } else {
        // A provider this build doesn't know is skipped, not refused (see
        // `retain_supported_providers`). Only a plugin to install that is
        // left with none of this build's providers is refused.
        let unknown = retain_supported_providers(&mut m);
        if m.providers.is_empty() && purpose == Purpose::Install {
            issues.push(ManifestIssue {
                field: "providers".into(),
                message: format!("names no provider this Fleetify supports: {unknown:?}"),
            });
        } else if !unknown.is_empty() {
            tracing::debug!(
                target: "plugins.manifest",
                "{}: skipping providers this build doesn't know: {unknown:?}",
                m.name
            );
        }
    }

    // Reject legacy root directories so plugins migrate cleanly.
    for legacy in LEGACY_ROOT_DIRS {
        let p = dir.join(legacy);
        if p.is_dir() {
            issues.push(ManifestIssue {
                field: format!("<root>/{legacy}/"),
                message: format!(
                    "legacy root directory present — move under .<provider>/{legacy}/ (per-provider layout)"
                ),
            });
        }
    }

    if !issues.is_empty() {
        return Err(invalid_with(
            format!("{PLUGIN_PATH}: schema validation failed"),
            issues,
        ));
    }

    // Auto-derive provides if absent / empty.
    if m.provides.is_empty() {
        m.provides = derive_provides(&m.declares);
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write_manifest(dir: &Path, body: &str) {
        let p = dir.join(".fleetify-plugin");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("plugin.json"), body).unwrap();
    }

    #[test]
    fn parse_plugin_happy_path_auto_derives_provides() {
        let tmp = tempdir().unwrap();
        write_manifest(
            tmp.path(),
            r#"{
                "name": "my-plugin",
                "version": "1.0.0",
                "providers": ["claude-code"],
                "declares": { "mcp_servers": 1, "providers": { "claude-code": { "skills": 2 } } }
            }"#,
        );
        let m = parse_plugin(tmp.path()).unwrap();
        assert_eq!(m.name, "my-plugin");
        assert_eq!(m.version, "1.0.0");
        // Auto-derived (provides was absent).
        assert_eq!(m.provides, vec!["mcp".to_string(), "skills".into()]);
    }

    #[test]
    fn parse_plugin_rejects_bad_name_and_bad_version() {
        let tmp = tempdir().unwrap();
        write_manifest(
            tmp.path(),
            r#"{
                "name": "Bad_Name",
                "version": "v1.0.0",
                "providers": ["unknown"],
                "declares": {}
            }"#,
        );
        let err = parse_plugin(tmp.path()).unwrap_err();
        let fields: Vec<&str> = err.issues.iter().map(|i| i.field.as_str()).collect();
        assert!(fields.contains(&"name"));
        assert!(fields.contains(&"version"));
        assert!(fields.contains(&"providers"));
    }

    #[test]
    fn parse_plugin_rejects_legacy_root_dirs() {
        let tmp = tempdir().unwrap();
        write_manifest(
            tmp.path(),
            r#"{
                "name": "ok",
                "version": "1.0.0",
                "providers": ["claude-code"],
                "declares": {}
            }"#,
        );
        // Old layout artifact.
        std::fs::create_dir_all(tmp.path().join("commands")).unwrap();
        let err = parse_plugin(tmp.path()).unwrap_err();
        let fields: Vec<&str> = err.issues.iter().map(|i| i.field.as_str()).collect();
        assert!(fields.contains(&"<root>/commands/"));
    }

    #[test]
    fn parse_plugin_missing_dir_returns_clear_error() {
        let tmp = tempdir().unwrap();
        let err = parse_plugin(tmp.path()).unwrap_err();
        assert!(err.message.contains("is not a plugin"));
    }
}
