//! Plugin installer — git-clone + manifest-parse + canonical
//! placement under `<FLEETIFY_HOME>/plugins/<name>/`. Phase-4 minimum
//! viable subset of `services/plugins/installer.py`.
//!
//! What this covers:
//! - `install_from_git(repo_url, plugin_path, secrets)`: clones the repo
//!   to a temp dir, locates the plugin at `plugin_path` (empty = repo
//!   root), parses `.fleetify-plugin/plugin.json`, validates name +
//!   semver + provider whitelist, rejects legacy root dirs, computes the
//!   canonical install path, places the plugin's subtree, materializes
//!   per-provider components + MCP servers (resolving `${secret:KEY}`).
//!   Refuses overwrites — caller must uninstall first. The marketplace
//!   router resolves `source_id` → `repo_url` before calling this.
//! - `uninstall(install_id)`: rm -rf the install dir + unmaterialize.
//!   Idempotent.
//!
//! What gets installed must be what the user was shown (`Approval`): the
//! clone must hold the version the marketplace listed, its real inventory
//! (`super::inventory`) may exceed the declared component counts only once
//! the user has confirmed that exact inventory, and an unattended update
//! that adds or changes an MCP server, a hook or a command waits for the
//! user.
//!
//! Deferred to follow-up commits:
//! - DB rows in plugin_installs / plugin_enablements (scope currently
//!   lives in `plugin_state.json` via `super::state`).
//! - Version pinning by tag / SHA (currently always tracks the
//!   default branch HEAD).

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{Declares, PluginManifest};
use super::{inventory, manifest, materializers, mcp_materialize};

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("clone failed: {0}")]
    Clone(String),
    #[error("manifest parse failed: {0}")]
    Manifest(String),
    #[error("plugin '{0}' already installed; uninstall first")]
    AlreadyInstalled(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("install path '{0}' resolves outside the plugins dir")]
    PathEscape(String),
    #[error("the plugin ships a symbolic link ({0}); plugins with symlinks aren't installed")]
    Symlink(String),
    #[error("plugin '{0}' is not installed")]
    NotInstalled(String),
    #[error("the plugin state can't be read ({0}); fix or remove it, then try again")]
    StateUnreadable(String),
    #[error(
        "the plugin's repository holds version {found}, not the {expected} the marketplace listed; refresh the marketplace and try again"
    )]
    VersionMismatch { expected: String, found: String },
    #[error("the plugin ships more than its listing shows: {}", describe_excess(&.0.excess))]
    NeedsConfirmation(Box<InventoryReview>),
    #[error("the update {}, so it waits for you to apply it", .0.join(", "))]
    NeedsReview(Vec<String>),
}

/// What the user approved for an install or update. Every field is
/// optional, so a request without them behaves as before, minus the
/// inventory check against the cloned manifest's own counts.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Approval {
    /// The version the user was shown; the clone must hold it.
    #[serde(default)]
    pub expected_version: Option<String>,
    /// The component counts the user was shown (the catalog's). Without
    /// them, the cloned manifest's own counts are used.
    #[serde(default)]
    pub expected_declares: Option<Declares>,
    /// The fingerprint of a real inventory the user confirmed although it
    /// exceeds the declared counts (`InventoryReview::fingerprint`).
    #[serde(default)]
    pub confirm_inventory: Option<String>,
    /// The user asked for this themselves. Without it an update counts as
    /// one nobody is watching (the launch sweep, or a request that doesn't
    /// say), and one that adds or changes a piece that runs code waits.
    #[serde(default)]
    pub attended: bool,
}

/// A real inventory beyond the declared counts, for the user to confirm.
#[derive(Debug, Clone, Serialize)]
pub struct InventoryReview {
    pub inventory: inventory::Inventory,
    pub excess: Vec<inventory::Excess>,
    pub fingerprint: String,
}

fn describe_excess(excess: &[inventory::Excess]) -> String {
    excess
        .iter()
        .map(|e| {
            format!(
                "{} {} where {} declared",
                e.found,
                e.kind.replace('_', " "),
                e.declared
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Check what the plugin at `root` would install against what the user
/// was shown, and return its inventory.
fn check_approval(
    m: &PluginManifest,
    root: &std::path::Path,
    approval: &Approval,
) -> Result<inventory::Inventory, InstallError> {
    if let Some(expected) = approval.expected_version.as_deref() {
        if expected != m.version {
            return Err(InstallError::VersionMismatch {
                expected: expected.to_string(),
                found: m.version.clone(),
            });
        }
    }
    let inv = inventory::read(root)?;
    let declared = approval.expected_declares.as_ref().unwrap_or(&m.declares);
    let excess = inventory::excess(&inv, declared);
    let fingerprint = inv.fingerprint();
    if !excess.is_empty() && approval.confirm_inventory.as_deref() != Some(fingerprint.as_str()) {
        return Err(InstallError::NeedsConfirmation(Box::new(InventoryReview {
            inventory: inv,
            excess,
            fingerprint,
        })));
    }
    Ok(inv)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallResult {
    pub install_id: String,
    pub install_path: String,
    pub manifest: Value,
    /// The backup folder the user's changes to the plugin's files moved to,
    /// if any did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

fn plugins_dir() -> PathBuf {
    fleetify_core::fleetify_home().join("plugins")
}

/// Clone `repo_url`, locate the plugin at `plugin_path` within the clone
/// (empty = the repo root, for a single-plugin repo), and place it at
/// `<FLEETIFY_HOME>/plugins/<manifest.name>/`. `install_id` matches the
/// on-disk dir name so subsequent endpoints can address the install by
/// name. `secrets` are forwarded to MCP materialization to resolve any
/// `${secret:KEY}` placeholders in the plugin's `mcp.json`.
pub async fn install_from_git(
    repo_url: &str,
    plugin_path: &str,
    secrets: &std::collections::BTreeMap<String, String>,
    approval: &Approval,
) -> Result<InstallResult, InstallError> {
    // 1. Clone to a temp dir under the plugins parent.
    let plugins = plugins_dir();
    std::fs::create_dir_all(&plugins)?;
    let tmp = plugins.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    let clone_res = clone_shallow(repo_url, &tmp).await;
    if !clone_res.ok {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Clone(format!(
            "git clone {repo_url} failed: {}",
            clone_res.stderr.trim()
        )));
    }

    // 2. Resolve the plugin root within the clone. A marketplace plugin
    //    lives in a subdir (`plugin_path`); a single-plugin repo carries
    //    its manifest at the clone root (`plugin_path` empty).
    let plugin_root = match plugin_subdir(&tmp, plugin_path)
        .and_then(|p| ensure_plain_tree(&tmp, &p).map(|()| p))
    {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };

    // 3. Parse the manifest from the plugin root.
    let m = manifest::parse_plugin(&plugin_root).map_err(|e| {
        let _ = std::fs::remove_dir_all(&tmp);
        InstallError::Manifest(e.to_string())
    })?;

    // 4. Compute the install path. `name` is kebab-validated in
    //    parse_plugin (`^[a-z0-9][a-z0-9-]*$` — no `/`, `\`, `.`, `:`), so
    //    the join is always a direct child of `plugins`. Defense-in-depth:
    //    confirm that, but WITHOUT fs::canonicalize — on Windows canonicalize
    //    returns a `\\?\` verbatim-prefixed path the plain joined path lacks,
    //    so a `starts_with` against it rejected EVERY valid install.
    let install_path = plugins.join(&m.name);
    if !name_stays_in_dir(&plugins, &m.name) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::PathEscape(
            install_path.to_string_lossy().into_owned(),
        ));
    }
    if install_path.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::AlreadyInstalled(m.name.clone()));
    }
    // What the files would install must be what the user was shown.
    if let Err(e) = check_approval(&m, &plugin_root, approval) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }

    // 5. Place the plugin dir. A root install renames the whole clone
    //    (fast path). A subdir install copies just the plugin's subtree
    //    so the clone's `.git` and sibling plugins stay out of the
    //    install dir, then drops the clone.
    if plugin_path.is_empty() {
        // Atomic-ish move: rename tmp → install_path. fs::rename across
        // filesystems can fail on Linux; fall back to a recursive copy.
        if let Err(e) = std::fs::rename(&tmp, &install_path) {
            if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(18 /* EXDEV */)
            {
                // Cross-device rename — fall back to recursive copy + cleanup.
                copy_dir_recursive(&tmp, &install_path)?;
                let _ = std::fs::remove_dir_all(&tmp);
            } else {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(e.into());
            }
        }
    } else {
        let copy_res = copy_dir_recursive(&plugin_root, &install_path);
        let _ = std::fs::remove_dir_all(&tmp);
        copy_res?;
    }

    // Nothing of this name is installed, so any state under it is left over
    // (older builds kept it at uninstall): take out what an earlier
    // uninstall couldn't, so the new copy is written, then start afresh.
    let stale = take_out_all(
        &m.name,
        super::state::get(&m.name).materialized.unwrap_or_default(),
    );
    if let Err(e) = super::state::remove(&m.name) {
        tracing::warn!(target: "plugins.installer", "clearing {}'s old state failed: {e}", m.name);
    }

    // Materialize per-provider components into ~/.claude/, ~/.gemini/,
    // ~/.codex/ for every provider the manifest declares. Best-effort —
    // a single provider's materialization failure (missing home dir,
    // permission error) logs + continues so the install still completes.
    let (materialization, written) = materialize_providers(&m.name, &install_path, &m.providers);
    record_materialized(&m.name, written, stale.left);

    // Materialize MCP servers into the shared registry — the per-bridge
    // emitters fan them out to every agent at spawn, so this one write
    // covers all MCP-capable providers. Install-time `secrets` resolve
    // `${secret:KEY}` placeholders in the plugin's mcp.json; a key the
    // user didn't supply stays literal (never blanked).
    let mcp_res = mcp_materialize::materialize_mcp(&install_path, secrets);
    record_mcp(&m.name, mcp_res.added.clone());

    // Persist the entered secrets so they can be viewed/edited later and
    // preserved across updates (the install-time map is otherwise lost
    // once it's been inlined into the registry).
    if let Err(e) =
        super::plugin_secrets::set_all(&fleetify_core::fleetify_home(), &m.name, secrets)
    {
        tracing::warn!(target: "plugins.installer", "secret persist failed for {}: {e}", m.name);
    }

    let mut manifest_value = serde_json::to_value(&m).unwrap_or(Value::Null);
    if let Some(obj) = manifest_value.as_object_mut() {
        obj.insert("materialization".into(), Value::Object(materialization));
        obj.insert(
            "mcp".into(),
            serde_json::to_value(&mcp_res).unwrap_or(Value::Null),
        );
    }
    Ok(InstallResult {
        install_id: m.name.clone(),
        install_path: install_path.to_string_lossy().into_owned(),
        manifest: manifest_value,
        backup: stale.backup.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// Materialize every provider component the manifest declares. Best-effort:
/// a single provider failure logs + continues. Returns the per-provider map
/// for the install/update response, and every path written.
fn materialize_providers(
    plugin_name: &str,
    install_path: &std::path::Path,
    providers: &[String],
) -> (serde_json::Map<String, Value>, Vec<String>) {
    let mut materialization: serde_json::Map<String, Value> = serde_json::Map::new();
    let mut written = Vec::new();
    for provider in providers {
        match materializers::materialize(plugin_name, install_path, provider) {
            Ok(r) => {
                written.extend(r.paths.iter().cloned());
                materialization.insert(
                    provider.clone(),
                    serde_json::to_value(r).unwrap_or(Value::Null),
                );
            }
            Err(e) => {
                tracing::warn!(target: "plugins.installer", "materialize.{provider} failed for {plugin_name}: {e}");
            }
        }
    }
    (materialization, written)
}

/// Record the paths an install wrote, each with a digest of every file it
/// wrote, plus `keep`: earlier paths not yet removed.
fn record_materialized(install_id: &str, paths: Vec<String>, keep: Vec<super::state::WrittenPath>) {
    let mut written: Vec<super::state::WrittenPath> = paths
        .into_iter()
        .map(|path| {
            let p = std::path::Path::new(&path);
            if p.is_dir() {
                super::state::WrittenPath {
                    files: inventory::folder_digests(p).unwrap_or_default(),
                    digest: None,
                    path,
                }
            } else {
                super::state::WrittenPath {
                    digest: inventory::file_digest(p).ok(),
                    files: Default::default(),
                    path,
                }
            }
        })
        .collect();
    let fresh: std::collections::BTreeSet<String> =
        written.iter().map(|w| w.path.clone()).collect();
    written.extend(keep.into_iter().filter(|k| !fresh.contains(&k.path)));
    if let Err(e) = super::state::set_materialized(install_id, written) {
        tracing::warn!(target: "plugins.installer", "recording {install_id}'s files failed: {e}");
    }
}

/// What taking an install's files out left behind: the paths it couldn't
/// take out (kept on the record for a retry), and the backup folder it
/// moved the user's files to, if it moved any.
struct TakenOut {
    left: Vec<super::state::WrittenPath>,
    backup: Option<PathBuf>,
}

/// Take what this install wrote out of the agents' homes, so none of it
/// stays live: files it wrote that still match their digest are deleted, as
/// are Python caches; everything else (a file it wrote that has since
/// changed, a file added to its folders, anything recorded without a
/// digest) moves to a backup folder under the Fleetify home. For an install
/// made before paths were recorded, the paths its files would write are
/// taken out with no digests, so whatever is there is backed up.
fn remove_materialized(install_id: &str, install_path: &std::path::Path) -> TakenOut {
    let written = match super::state::get(install_id).materialized {
        Some(written) => written,
        None => legacy_paths(install_path),
    };
    take_out_all(install_id, written)
}

/// The paths a legacy install's files would write that exist, with no
/// digests.
fn legacy_paths(install_path: &std::path::Path) -> Vec<super::state::WrittenPath> {
    let Ok(old) = manifest::parse_plugin(install_path) else {
        return Vec::new();
    };
    old.providers
        .iter()
        .filter_map(|p| materializers::planned_paths(&old.name, install_path, p).ok())
        .flat_map(|r| r.paths)
        .filter(|p| std::fs::symlink_metadata(p).is_ok())
        .map(|path| super::state::WrittenPath {
            path,
            digest: None,
            files: Default::default(),
        })
        .collect()
}

/// The folders of an agent's home that plugin components are written into.
const KIND_FOLDERS: &[&str] = &[
    "skills", "commands", "prompts", "agents", "hooks", "plugins",
];

/// Whether a recorded path may be taken out. The record is read from a file
/// on disk, so it is checked: an absolute path, without `..`, exactly where
/// a plugin's component goes (`<agent home>/<kind folder>/<name>`).
fn removable(path: &std::path::Path) -> bool {
    use super::providers::{provider_home, COMPONENT_PROVIDERS};
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && COMPONENT_PROVIDERS
            .iter()
            .filter_map(|p| provider_home(p))
            .any(|home| {
                path.strip_prefix(&home).is_ok_and(|rel| {
                    let mut parts = rel.components();
                    let kind = parts.next().and_then(|c| c.as_os_str().to_str());
                    kind.is_some_and(|k| KIND_FOLDERS.contains(&k))
                        && parts.next().is_some()
                        && parts.next().is_none()
                })
            })
}

fn take_out_all(install_id: &str, written: Vec<super::state::WrittenPath>) -> TakenOut {
    // The name becomes a folder under the backups: refuse one that could
    // leave it (the record is read from a file on disk).
    if !super::types::is_valid_name(install_id) {
        tracing::warn!(target: "plugins.installer", "not taking out files recorded under an invalid plugin name");
        return TakenOut {
            left: written,
            backup: None,
        };
    }
    let mut backup = Backup::new(install_id);
    let mut left = Vec::new();
    for w in written {
        if !removable(std::path::Path::new(&w.path)) {
            tracing::warn!(target: "plugins.installer", "dropping a recorded path outside the agents' component folders");
            continue;
        }
        if let Err(e) = take_out(&w, &mut backup) {
            tracing::warn!(target: "plugins.installer", "couldn't take {} out: {e}", w.path);
            left.push(w);
        }
    }
    TakenOut {
        left,
        backup: backup.used(),
    }
}

/// A cache an agent writes next to code it runs: deleted, not kept.
fn is_cache(rel: &str) -> bool {
    rel.split('/').any(|c| c == "__pycache__") || rel.ends_with(".pyc")
}

/// A name beside `path` to move it to before it is walked and removed.
fn staging_name(path: &std::path::Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let id = uuid::Uuid::new_v4().simple().to_string();
    path.with_file_name(format!(".{name}.fleetify-removing-{}", &id[..8]))
}

fn take_out(w: &super::state::WrittenPath, backup: &mut Backup) -> std::io::Result<()> {
    let path = std::path::Path::new(&w.path);
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.is_dir() {
        // Moved aside first, so nothing written to it meanwhile escapes the
        // walk; put back if its files can't be backed up.
        let staged = staging_name(path);
        std::fs::rename(path, &staged)?;
        match back_up_folder(w, &staged, path, backup) {
            Ok(()) => std::fs::remove_dir_all(&staged),
            Err(e) => {
                let _ = std::fs::rename(&staged, path);
                Err(e)
            }
        }
    } else if meta.is_file()
        && w.digest
            .as_ref()
            .is_some_and(|d| inventory::file_digest(path).ok().as_ref() == Some(d))
    {
        std::fs::remove_file(path)
    } else {
        // Changed, recorded without a digest, or replaced by a link.
        backup.put(path, path)
    }
}

/// Back up what in the folder at `staged` (moved there from `original`)
/// isn't the plugin's own unchanged file or a cache. Walked without
/// following links: a link below it is moved as a link.
fn back_up_folder(
    w: &super::state::WrittenPath,
    staged: &std::path::Path,
    original: &std::path::Path,
    backup: &mut Backup,
) -> std::io::Result<()> {
    let mut keep = Vec::new();
    for ent in walkdir::WalkDir::new(staged)
        .min_depth(1)
        .follow_links(false)
        .follow_root_links(false)
    {
        let ent = ent.map_err(std::io::Error::other)?;
        if ent.file_type().is_dir() {
            continue;
        }
        let rel = ent
            .path()
            .strip_prefix(staged)
            .unwrap_or(ent.path())
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if is_cache(&rel) {
            continue;
        }
        let unchanged = ent.file_type().is_file()
            && w.files
                .get(&rel)
                .is_some_and(|d| inventory::file_digest(ent.path()).ok().as_ref() == Some(d));
        if !unchanged {
            keep.push((ent.into_path(), rel));
        }
    }
    for (item, rel) in keep {
        backup.put(&item, &original.join(rel))?;
    }
    Ok(())
}

/// One backup folder, `plugin-backups/<plugin>/<time>-<id>` under the
/// Fleetify home, private to the user, and kept only once something was
/// moved into it. Nothing in it is ever overwritten, and nothing is created
/// through a link.
struct Backup {
    dir: PathBuf,
    created: bool,
}

const STAMP_FORMAT: &str = "%Y%m%dT%H%M%S%.3fZ";

impl Backup {
    fn new(install_id: &str) -> Self {
        let stamp = chrono::Utc::now().format(STAMP_FORMAT);
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self {
            dir: backups_root()
                .join(install_id)
                .join(format!("{stamp}-{}", &id[..8])),
            created: false,
        }
    }

    fn used(&self) -> Option<PathBuf> {
        self.created.then(|| self.dir.clone())
    }

    /// Move `item` (a file or a link, never followed) into the backup, kept
    /// under the absolute path `as_path`.
    fn put(&mut self, item: &std::path::Path, as_path: &std::path::Path) -> std::io::Result<()> {
        let fresh = !self.created;
        if fresh {
            std::fs::create_dir_all(fleetify_core::fleetify_home())?;
            let root = backups_root();
            private_dir(&root)?;
            if let Some(plugin) = self.dir.parent() {
                private_dir(plugin)?;
            }
            private_dir(&self.dir)?;
        }
        let rel: PathBuf = as_path
            .components()
            .filter(|c| matches!(c, std::path::Component::Normal(_)))
            .collect();
        let mut dest = self.dir.join(rel);
        if let Some(parent) = dest.parent() {
            // Inside this backup's own fresh folder.
            let mut b = std::fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(parent)?;
        }
        let mut n = 1;
        while std::fs::symlink_metadata(&dest).is_ok() {
            let name = as_path.file_name().unwrap_or_default().to_string_lossy();
            dest.set_file_name(format!("{name}.{n}"));
            n += 1;
        }
        if let Err(e) = move_item(item, &dest) {
            // Nothing moved into a folder made for this move: don't leave it.
            if fresh {
                let _ = std::fs::remove_dir_all(&self.dir);
            }
            return Err(e);
        }
        self.created = true;
        tracing::info!(target: "plugins.installer", "moved a changed plugin file to {}", dest.display());
        Ok(())
    }
}

/// Rename `item` to `dest`; across devices only, copy it (a regular file, or
/// on Unix a link as a link) and remove the original, undoing the copy if
/// the original can't be removed.
fn move_item(item: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    match std::fs::rename(item, dest) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() != std::io::ErrorKind::CrossesDevices => return Err(e),
        Err(_) => {}
    }
    let meta = std::fs::symlink_metadata(item)?;
    if meta.is_file() {
        std::fs::copy(item, dest)?;
    } else {
        #[cfg(unix)]
        {
            if !meta.file_type().is_symlink() {
                return Err(std::io::Error::other("not a file or a link"));
            }
            std::os::unix::fs::symlink(std::fs::read_link(item)?, dest)?;
        }
        #[cfg(not(unix))]
        return Err(std::io::Error::other(
            "only a regular file can be moved to another drive",
        ));
    }
    if let Err(e) = std::fs::remove_file(item) {
        let _ = std::fs::remove_file(dest);
        return Err(e);
    }
    Ok(())
}

fn backups_root() -> PathBuf {
    fleetify_core::fleetify_home().join("plugin-backups")
}

/// Make `dir` a real folder for this user only: create it if missing, and
/// refuse a link or anything else that isn't a folder, so nothing is created
/// or changed through one.
fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(std::io::Error::other(format!(
                "{} isn't a folder (a link?); not backing up into it",
                dir.display()
            )))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new().mode(0o700).create(dir)?;
            }
            #[cfg(not(unix))]
            std::fs::create_dir(dir)?;
        }
        Err(e) => return Err(e),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Take out what an earlier removal of `install_id` left, and keep on its
/// record only what still couldn't be taken out. The rest of its state stays.
fn retry_leftovers(install_id: &str, left: Vec<super::state::WrittenPath>) -> Option<PathBuf> {
    let out = take_out_all(install_id, left);
    if let Err(e) = super::state::set_materialized(install_id, out.left) {
        tracing::warn!(target: "plugins.installer", "updating {install_id}'s state failed: {e}");
    }
    out.backup
}

/// At startup, before the server takes requests: retry what earlier
/// removals couldn't take out, for plugins that are removed (their install
/// folder is gone) or turned off, none of whose files should be live; and
/// take out folders a removal had moved aside when the process stopped.
pub fn retry_leftovers_at_startup() {
    take_out_staging_leftovers();
    for (id, st) in super::state::load().plugins {
        if !super::types::is_valid_name(&id) {
            continue;
        }
        let Some(left) = st.materialized.filter(|l| !l.is_empty()) else {
            continue;
        };
        if !plugins_dir().join(&id).exists() || !st.master_enabled {
            retry_leftovers(&id, left);
        }
    }
}

/// The original name of a folder a removal moved aside
/// (`.<name>.fleetify-removing-<8 hex digits>`), if `staged` is one.
fn staged_original_name(staged: &str) -> Option<&str> {
    let (rest, id) = staged
        .strip_prefix('.')?
        .rsplit_once(".fleetify-removing-")?;
    (!rest.is_empty() && id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(rest)
}

/// Folders a removal moved aside (`staging_name`) and didn't finish
/// removing, because the process stopped. Found in each agent's component
/// folders; only real folders, never a link. None of their files can be
/// told from a user's any more, so all but caches are backed up.
fn take_out_staging_leftovers() {
    use super::providers::{provider_home, COMPONENT_PROVIDERS};
    // Never a valid plugin name, so no plugin's backups share it.
    let mut backup = Backup::new("_leftovers");
    let no_digests = super::state::WrittenPath {
        path: String::new(),
        digest: None,
        files: Default::default(),
    };
    for home in COMPONENT_PROVIDERS.iter().filter_map(|p| provider_home(p)) {
        for kind in KIND_FOLDERS {
            let dir = home.join(kind);
            // The kind folder itself may be a link (followed); its entries
            // are checked without following links.
            if !std::fs::metadata(&dir).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for ent in rd.flatten() {
                if !ent.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let name = ent.file_name().to_string_lossy().into_owned();
                let Some(original) = staged_original_name(&name) else {
                    continue;
                };
                let staged = ent.path();
                match back_up_folder(&no_digests, &staged, &dir.join(original), &mut backup) {
                    Ok(()) => {
                        if let Err(e) = std::fs::remove_dir_all(&staged) {
                            tracing::warn!(target: "plugins.installer", "couldn't remove {}: {e}", staged.display());
                        }
                    }
                    Err(e) => {
                        tracing::warn!(target: "plugins.installer", "couldn't back up {}: {e}", staged.display())
                    }
                }
            }
        }
    }
}

/// The time in a backup folder's name (`<time>-<8 hex digits>`).
fn stamp_time(name: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let (stamp, id) = name.rsplit_once('-')?;
    if id.len() != 8 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    chrono::NaiveDateTime::parse_from_str(stamp, STAMP_FORMAT)
        .ok()
        .map(|t| t.and_utc())
}

/// Every backup folder: `(plugin, folder, time)`. Only real folders are
/// read, never a link, and only folders named like a backup.
fn backup_folders() -> Vec<(String, PathBuf, chrono::DateTime<chrono::Utc>)> {
    let root = backups_root();
    if !std::fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let Ok(plugins) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for plugin in plugins.flatten() {
        if !plugin.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(stamps) = std::fs::read_dir(plugin.path()) else {
            continue;
        };
        for stamp in stamps.flatten() {
            if !stamp.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if let Some(when) = stamp_time(&stamp.file_name().to_string_lossy()) {
                out.push((
                    plugin.file_name().to_string_lossy().into_owned(),
                    stamp.path(),
                    when,
                ));
            }
        }
    }
    out
}

/// Prune plugin backups older than 30 days, going by the time in their name.
pub fn prune_old_backups() {
    let now = chrono::Utc::now();
    let mut plugins = std::collections::BTreeSet::new();
    for (plugin, folder, when) in backup_folders() {
        plugins.insert(plugin);
        if now - when > chrono::Duration::days(30) {
            let staged = staging_name(&folder);
            if std::fs::rename(&folder, &staged).is_ok() {
                let _ = std::fs::remove_dir_all(&staged);
            }
        }
    }
    for plugin in plugins {
        // Gone once empty.
        let _ = std::fs::remove_dir(backups_root().join(plugin));
    }
}

/// One plugin backup folder, for the marketplace's list of recent backups.
#[derive(Debug, Clone, Serialize)]
pub struct BackupFolder {
    pub plugin: String,
    pub path: String,
    /// RFC 3339.
    pub time: String,
}

/// Every plugin backup folder, newest first.
pub fn list_backups() -> Vec<BackupFolder> {
    let mut all = backup_folders();
    all.sort_by_key(|entry| std::cmp::Reverse(entry.2));
    all.into_iter()
        .map(|(plugin, path, when)| BackupFolder {
            plugin,
            path: path.to_string_lossy().into_owned(),
            time: when.to_rfc3339(),
        })
        .collect()
}

/// Update an installed plugin in place: re-clone the source at HEAD,
/// unmaterialize the OLD components/MCP, swap the install dir, then
/// re-materialize and re-apply the PRESERVED secrets. Does NOT touch the
/// secret store or plugin_state (scopes/auto_update survive). Unlike
/// `uninstall`, secrets are kept; unlike `install_from_git`, an existing
/// install dir is expected (overwritten).
pub async fn update_from_git(
    install_id: &str,
    repo_url: &str,
    plugin_path: &str,
    approval: &Approval,
) -> Result<InstallResult, InstallError> {
    let plugins = plugins_dir();
    let install_path = plugins.join(install_id);
    let secrets = super::plugin_secrets::get(&fleetify_core::fleetify_home(), install_id);

    // 1. Clone to staging FIRST — only touch the installed dir after success.
    std::fs::create_dir_all(&plugins)?;
    let tmp = plugins.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    let clone_res = clone_shallow(repo_url, &tmp).await;
    if !clone_res.ok {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Clone(format!(
            "git clone {repo_url} failed: {}",
            clone_res.stderr.trim()
        )));
    }
    let plugin_root = match plugin_subdir(&tmp, plugin_path)
        .and_then(|p| ensure_plain_tree(&tmp, &p).map(|()| p))
    {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };
    let m = match manifest::parse_plugin(&plugin_root) {
        Ok(m) => m,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(InstallError::Manifest(e.to_string()));
        }
    };
    if m.name != install_id {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Manifest(format!(
            "plugin renamed ({install_id} -> {}); reinstall to apply",
            m.name
        )));
    }
    // The update must be what the user was shown, and one nobody is
    // watching applies only when it adds or changes no piece that runs code.
    let new_inventory = match check_approval(&m, &plugin_root, approval) {
        Ok(inv) => inv,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };
    if !approval.attended {
        let reasons = inventory::read(&install_path)
            .map(|old| inventory::changes_needing_review(&old, &new_inventory));
        let held = match reasons {
            Ok(r) if r.is_empty() => None,
            Ok(r) => Some(InstallError::NeedsReview(r)),
            Err(e) => Some(e.into()),
        };
        if let Some(e) = held {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    }

    // 2. Unmaterialize the OLD install (components + its own MCP servers),
    //    preserving secrets. The servers' entries are kept aside so one that
    //    keeps its URL keeps its sign-in settings.
    let taken = remove_materialized(install_id, &install_path);
    let owned_before = owned_mcp(install_id, &install_path);
    let previous: std::collections::BTreeMap<String, Value> = owned_before
        .iter()
        .filter_map(|n| crate::services::mcp_registry::get(n).map(|c| (n.clone(), c)))
        .collect();
    mcp_materialize::remove_servers(&owned_before);

    // 3. Swap the dir: drop old, place new subtree.
    let _ = std::fs::remove_dir_all(&install_path);
    if plugin_path.trim_matches('/').is_empty() {
        if std::fs::rename(&tmp, &install_path).is_err() {
            copy_dir_recursive(&tmp, &install_path)?;
            let _ = std::fs::remove_dir_all(&tmp);
        }
    } else {
        let copy_res = copy_dir_recursive(&plugin_root, &install_path);
        let _ = std::fs::remove_dir_all(&tmp);
        copy_res?;
    }

    // 4. Re-materialize the NEW install + re-apply preserved secrets. Step 2
    //    dropped this install's own servers, so they're added afresh; a name
    //    that is someone else's entry is skipped, never overwritten. A server
    //    the new version no longer ships loses its stored sign-in.
    //    A plugin that is turned off stays off: its files aren't written.
    let (materialization, written) = if super::state::toggles().is_enabled(install_id) {
        materialize_providers(&m.name, &install_path, &m.providers)
    } else {
        (serde_json::Map::new(), Vec::new())
    };
    record_materialized(&m.name, written, taken.left);
    let mcp_res = mcp_materialize::materialize_mcp_keeping(&install_path, &secrets, &previous);
    for gone in owned_before.iter().filter(|n| !mcp_res.added.contains(n)) {
        crate::services::mcp_secrets::delete(gone);
    }
    record_mcp(&m.name, mcp_res.added.clone());

    let mut manifest_value = serde_json::to_value(&m).unwrap_or(Value::Null);
    if let Some(obj) = manifest_value.as_object_mut() {
        obj.insert("materialization".into(), Value::Object(materialization));
        obj.insert(
            "mcp".into(),
            serde_json::to_value(&mcp_res).unwrap_or(Value::Null),
        );
    }
    Ok(InstallResult {
        install_id: m.name.clone(),
        install_path: install_path.to_string_lossy().into_owned(),
        manifest: manifest_value,
        backup: taken.backup.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// The MCP servers this install owns: those it recorded adding. For an
/// install made before that was recorded, they're worked out once from the
/// registry (the entries still as the plugin wrote them) and recorded.
pub fn owned_mcp(install_id: &str, install_path: &std::path::Path) -> Vec<String> {
    if let Some(names) = super::state::get(install_id).mcp_servers {
        return names;
    }
    let secrets = super::plugin_secrets::get(&fleetify_core::fleetify_home(), install_id);
    let names = mcp_materialize::infer_owned(install_path, &secrets);
    record_mcp(install_id, names.clone());
    names
}

fn record_mcp(install_id: &str, names: Vec<String>) {
    if let Err(e) = super::state::set_mcp_servers(install_id, names) {
        tracing::warn!(target: "plugins.installer", "recording {install_id}'s MCP servers failed: {e}");
    }
}

/// Store edited secrets and re-apply them to this install's own MCP
/// servers, never to another entry that shares a name.
pub fn set_secrets(
    install_id: &str,
    patch: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let dir = plugins_dir().join(install_id);
    // Ownership is worked out against the secrets the entries hold now.
    let owned = owned_mcp(install_id, &dir);
    let home = fleetify_core::fleetify_home();
    super::plugin_secrets::merge(&home, install_id, patch)?;
    mcp_materialize::rematerialize_owned(
        &dir,
        &super::plugin_secrets::get(&home, install_id),
        &owned,
    );
    Ok(())
}

/// Turn a plugin on or off. Off removes the files it wrote into the agents'
/// homes (skills, commands, sub-agents, hooks); its MCP servers stay in the
/// registry but no session mounts them and no probe starts them; and its
/// templates, workflows and Fleetify commands are hidden. On writes the
/// files back. Setting the state it already has changes nothing. Returns
/// the backup folder the user's changes moved to, if turning it off moved
/// any.
pub fn set_enabled(install_id: &str, enabled: bool) -> Result<Option<PathBuf>, InstallError> {
    let dir = existing_install(install_id)?;
    // Its servers must be on record before the spawn-time filter reads them.
    let owned = owned_mcp(install_id, &dir);
    let was = super::state::get(install_id).master_enabled;
    let mut backup = None;
    super::state::set_master_enabled(install_id, enabled)?;
    if was == enabled && !enabled {
        // Turned off again: retry what is still on the record.
        let left = super::state::get(install_id)
            .materialized
            .unwrap_or_default();
        if !left.is_empty() {
            backup = retry_leftovers(install_id, left);
        }
    }
    if was != enabled {
        if enabled {
            let m =
                manifest::parse_plugin(&dir).map_err(|e| InstallError::Manifest(e.to_string()))?;
            let (_, written) = materialize_providers(&m.name, &dir, &m.providers);
            let left = super::state::get(install_id)
                .materialized
                .unwrap_or_default();
            record_materialized(install_id, written, left);
        } else {
            let out = remove_materialized(install_id, &dir);
            record_materialized(install_id, Vec::new(), out.left);
            backup = out.backup;
        }
    }
    for name in &owned {
        crate::services::mcp_status::forget(name);
    }
    Ok(backup)
}

/// Once per install made before its files and MCP servers were recorded:
/// record them. One that was turned off then has its files removed now,
/// as turning a plugin off does today. Run at startup.
pub fn record_legacy_installs() {
    let Ok(rd) = std::fs::read_dir(plugins_dir()) else {
        return;
    };
    for ent in rd.flatten() {
        let id = ent.file_name().to_string_lossy().into_owned();
        let dir = ent.path();
        if id.starts_with('.') || !dir.is_dir() {
            continue;
        }
        let Ok(m) = manifest::parse_plugin(&dir) else {
            continue;
        };
        owned_mcp(&id, &dir);
        let st = super::state::get(&id);
        if st.materialized.is_some() {
            continue;
        }
        if st.master_enabled {
            let present = m
                .providers
                .iter()
                .filter_map(|p| materializers::planned_paths(&m.name, &dir, p).ok())
                .flat_map(|r| r.paths)
                .filter(|p| std::fs::symlink_metadata(p).is_ok())
                .collect();
            record_materialized(&id, present, Vec::new());
        } else {
            let out = remove_materialized(&id, &dir);
            record_materialized(&id, Vec::new(), out.left);
        }
    }
}

/// The install dir of `install_id`, refusing an id that could leave the
/// plugins dir or names nothing installed.
fn existing_install(install_id: &str) -> Result<PathBuf, InstallError> {
    if install_id.is_empty()
        || install_id.contains('/')
        || install_id.contains('\\')
        || install_id.contains("..")
    {
        return Err(InstallError::PathEscape(install_id.into()));
    }
    let dir = plugins_dir().join(install_id);
    if !dir.is_dir() {
        return Err(InstallError::NotInstalled(install_id.into()));
    }
    Ok(dir)
}

pub fn uninstall(install_id: &str) -> Result<Option<PathBuf>, InstallError> {
    // Refuse anything with a slash or `..` — `install_id` is the
    // plugin name which is kebab-validated, but the caller might send
    // garbage. Defense in depth.
    if install_id.is_empty()
        || install_id.contains('/')
        || install_id.contains('\\')
        || install_id.contains("..")
    {
        return Err(InstallError::PathEscape(install_id.into()));
    }
    // Without a readable record of what it wrote, refuse rather than guess.
    if let super::state::Toggles::Unreadable = super::state::toggles() {
        return Err(InstallError::StateUnreadable(
            fleetify_core::fleetify_home()
                .join("plugin_state.json")
                .to_string_lossy()
                .into_owned(),
        ));
    }
    let dir = plugins_dir().join(install_id);
    if !dir.exists() {
        // Idempotent; but retry what an earlier uninstall couldn't take out.
        let left = super::state::get(install_id)
            .materialized
            .unwrap_or_default();
        if left.is_empty() {
            return Ok(None);
        }
        return Ok(retry_leftovers(install_id, left));
    }
    // Remove what the install wrote into the agents' homes BEFORE the
    // install dir goes (a legacy install's paths are read from its files).
    let taken = remove_materialized(install_id, &dir);
    // Drop the MCP servers this install added, and their stored sign-ins;
    // a same-named entry of the user's was never this plugin's and stays.
    let owned = owned_mcp(install_id, &dir);
    mcp_materialize::remove_servers(&owned);
    for name in &owned {
        crate::services::mcp_secrets::delete(name);
    }
    super::plugin_secrets::delete(&fleetify_core::fleetify_home(), install_id);
    std::fs::remove_dir_all(&dir)?;
    if let Err(e) = super::state::remove(install_id) {
        tracing::warn!(target: "plugins.installer", "forgetting {install_id}'s state failed: {e}");
    }
    // Keep what couldn't be taken out on the record, for a later retry.
    if !taken.left.is_empty() {
        if let Err(e) = super::state::set_materialized(install_id, taken.left) {
            tracing::warn!(target: "plugins.installer", "recording {install_id}'s leftovers failed: {e}");
        }
    }
    Ok(taken.backup)
}

struct RunOutput {
    ok: bool,
    #[allow(dead_code)]
    stdout: String,
    stderr: String,
}

/// `git clone --depth 1 --single-branch -- <repo_url> <dest>`, run so it
/// can't hang or outlive its timeout: the update sweep runs it unattended.
/// No terminal prompt (a private or deleted repo fails instead of waiting
/// on a credential question; the system credential helper still serves
/// private repos), and the clone is killed when its 90 s are up, rather
/// than writing on into a staging dir the caller has already removed. The
/// URL follows `--`, and the destination goes in as a path, not a string.
async fn clone_shallow(repo_url: &str, dest: &std::path::Path) -> RunOutput {
    let cmd = fleetify_core::git::tokio_command(
        None,
        &["clone", "--depth", "1", "--single-branch", "--"],
    )
    .await;
    let mut cmd = match cmd {
        Ok(cmd) => cmd,
        Err(e) => {
            return RunOutput {
                ok: false,
                stdout: String::new(),
                stderr: e.to_string(),
            }
        }
    };
    cmd.arg(repo_url)
        .arg(dest)
        .stdin(std::process::Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(90), cmd.output()).await {
        Ok(Ok(o)) => RunOutput {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Ok(Err(e)) => RunOutput {
            ok: false,
            stdout: String::new(),
            stderr: e.to_string(),
        },
        Err(_) => RunOutput {
            ok: false,
            stdout: String::new(),
            stderr: "git clone timed out".into(),
        },
    }
}

/// Copy a plugin tree. A symlink is refused, never followed: copying it
/// would copy whatever it points at.
fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("refusing to copy the symlink {}", from.display()),
            ));
        } else if kind.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Resolve a plugin's directory inside a freshly-cloned repo. An empty
/// `plugin_path` is the repo root (single-plugin repo); otherwise it's a
/// subdir within a marketplace source. Rejects traversal / absolute paths
/// so a hostile catalog entry can't point the install outside the clone.
fn plugin_subdir(clone: &std::path::Path, plugin_path: &str) -> Result<PathBuf, InstallError> {
    let trimmed = plugin_path.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(clone.to_path_buf());
    }
    // Plain folder names only, read the same on every platform: no `..`, no
    // root, no `\` (a separator on Windows), and no `:`, which on Windows
    // names a drive (`C:x` is relative to that drive's folder, and joining
    // it replaces the clone path) or a stream. A `.` part is skipped, as in
    // the `./plugins/x` sources marketplaces write.
    let escapes =
        trimmed.contains("..") || plugin_path.starts_with('/') || plugin_path.contains(['\\', ':']);
    if escapes {
        return Err(InstallError::PathEscape(plugin_path.into()));
    }
    let mut out = clone.to_path_buf();
    for part in std::path::Path::new(trimmed).components() {
        match part {
            std::path::Component::Normal(name) => out.push(name),
            std::path::Component::CurDir => {}
            _ => return Err(InstallError::PathEscape(plugin_path.into())),
        }
    }
    Ok(out)
}

/// Refuse a plugin whose folder leaves the clone, or whose files include a
/// symlink: the files are copied into the agents' homes, and a symlink would
/// copy whatever it points at (a key, a credentials file). The clone's own
/// `.git` is skipped; nothing is installed from it.
fn ensure_plain_tree(clone: &std::path::Path, root: &std::path::Path) -> Result<(), InstallError> {
    let root_real = match root.canonicalize() {
        Ok(p) => p,
        // No such folder: the manifest parse reports it.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if !root_real.starts_with(clone.canonicalize()?) {
        return Err(InstallError::Symlink(root.to_string_lossy().into_owned()));
    }
    let walk = walkdir::WalkDir::new(&root_real)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !(e.depth() == 1 && e.file_name() == ".git"));
    for ent in walk {
        let ent = ent.map_err(std::io::Error::other)?;
        if ent.depth() > 0 && ent.path_is_symlink() {
            let rel = ent.path().strip_prefix(&root_real).unwrap_or(ent.path());
            return Err(InstallError::Symlink(rel.to_string_lossy().into_owned()));
        }
    }
    Ok(())
}

/// True iff joining `name` onto `parent` yields a direct child of `parent`
/// — i.e. `name` introduced no path separator or `..`. The kebab-case name
/// validation in `parse_plugin` already guarantees this; this is the
/// defense-in-depth confirmation, deliberately avoiding `fs::canonicalize`
/// (whose Windows `\\?\` verbatim prefix made the old `starts_with` check
/// reject every install).
fn name_stays_in_dir(parent: &std::path::Path, name: &str) -> bool {
    parent.join(name).parent() == Some(parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn uninstall_rejects_traversal() {
        // `..` or `/` in install_id must error before any disk touch.
        let r = uninstall("../escape");
        assert!(matches!(r, Err(InstallError::PathEscape(_))));
        let r = uninstall("foo/bar");
        assert!(matches!(r, Err(InstallError::PathEscape(_))));
        let r = uninstall("");
        assert!(matches!(r, Err(InstallError::PathEscape(_))));
    }

    #[test]
    fn plugin_subdir_resolves_and_rejects_traversal() {
        let base = std::path::Path::new("/clone");
        // Empty path = repo root (single-plugin repo).
        assert_eq!(plugin_subdir(base, "").unwrap(), base.to_path_buf());
        assert_eq!(plugin_subdir(base, "/").unwrap(), base.to_path_buf());
        // A marketplace subdir joins under the clone.
        assert_eq!(
            plugin_subdir(base, "plugins/diff-summarizer").unwrap(),
            base.join("plugins/diff-summarizer")
        );
        // Traversal / absolute paths are refused before any disk touch.
        assert!(matches!(
            plugin_subdir(base, "../escape"),
            Err(InstallError::PathEscape(_))
        ));
        assert!(matches!(
            plugin_subdir(base, "a/../../b"),
            Err(InstallError::PathEscape(_))
        ));
        assert!(matches!(
            plugin_subdir(base, "/abs"),
            Err(InstallError::PathEscape(_))
        ));
    }

    /// Only plain folder names below the clone: no parent, root or drive
    /// parts, and no `:` (on Windows `C:x` is relative to another drive's
    /// folder, and joining it replaces the clone path).
    #[test]
    fn plugin_subdir_refuses_drive_and_root_parts() {
        let base = std::path::Path::new("/clone");
        for bad in [
            "C:evil",
            "C:/evil",
            "plugins/C:evil",
            "a:b",
            "a\\..\\..\\b",
            "\\\\server\\share",
            "plugins/../..",
            "..",
        ] {
            assert!(
                matches!(plugin_subdir(base, bad), Err(InstallError::PathEscape(_))),
                "{bad:?} must be refused"
            );
        }
        // A `./` prefix, as marketplace manifests write sources, stays fine.
        assert_eq!(
            plugin_subdir(base, "./plugins/x").unwrap(),
            base.join("plugins").join("x")
        );
    }

    #[test]
    fn name_stays_in_dir_accepts_kebab_rejects_separators() {
        let base = std::path::Path::new("/home/me/.fleetify/plugins");
        // Kebab-validated names install as a direct child — must pass.
        // (The old fs::canonicalize + starts_with check rejected these on
        // Windows because canonicalize prepends a `\\?\` verbatim prefix.)
        assert!(name_stays_in_dir(base, "neon"));
        assert!(name_stays_in_dir(base, "diff-summarizer"));
        // A separator or `..` would escape the plugins dir — must fail
        // (parse_plugin's name validation blocks these upstream too).
        assert!(!name_stays_in_dir(base, "a/b"));
        assert!(!name_stays_in_dir(base, "../escape"));
    }

    #[test]
    fn uninstall_missing_dir_is_idempotent_ok() {
        let r = uninstall("definitely-not-an-installed-plugin-xyzzy");
        assert!(r.is_ok());
    }

    /// Run `git <args>` in `cwd` with author/committer identity pinned so
    /// commits succeed on a CI box that has no global git config.
    fn git(cwd: &std::path::Path, args: &[&str]) {
        let out = fleetify_core::process::command("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Write a minimal-but-valid demo plugin at `<root>/demo` for `version`.
    /// Manifest carries the required `declares` (one MCP server) and an
    /// `mcp.json` whose `demo_srv` env `TOK` is a `${secret:TOK}` placeholder
    /// — so a preserved secret is observable in the materialized registry.
    fn write_demo_plugin(root: &std::path::Path, version: &str) {
        let plugin = root.join("demo");
        let meta = plugin.join(".fleetify-plugin");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            meta.join("plugin.json"),
            format!(
                r#"{{
                    "name": "demo",
                    "version": "{version}",
                    "providers": ["claude-code"],
                    "declares": {{ "mcp_servers": 1 }}
                }}"#
            ),
        )
        .unwrap();
        std::fs::write(
            plugin.join("mcp.json"),
            r#"{ "mcpServers": { "demo_srv": { "type": "stdio", "command": "x",
                "env": { "TOK": "${secret:TOK}" } } } }"#,
        )
        .unwrap();
    }

    // Holds the home_lock across the install/update awaits on purpose: it
    // serialises FLEETIFY_HOME mutation against sibling tests, and the awaited
    // git/fs work never contends on the lock itself.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn update_from_git_bumps_version_and_preserves_secret() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("FLEETIFY_HOME", home.path());

        // Build a v0.1.0 plugin in a git repo, served over file://.
        let src = tempfile::tempdir().unwrap();
        write_demo_plugin(src.path(), "0.1.0");
        git(src.path(), &["init", "-q"]);
        git(src.path(), &["add", "-A"]);
        git(src.path(), &["commit", "-q", "-m", "v0.1.0"]);
        let repo_url = format!("file://{}", src.path().display());

        // Install with a secret; this proves the manifest + mcp.json are valid.
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("TOK".to_string(), "sekret".to_string());
        install_from_git(&repo_url, "demo", &secrets, &Approval::default())
            .await
            .unwrap();
        // Sanity: the secret resolved into the registry on install.
        let installed_mcp = crate::services::mcp_registry::get("demo_srv").unwrap();
        assert_eq!(installed_mcp["env"]["TOK"], "sekret");

        // Bump the source to 0.2.0 and commit.
        write_demo_plugin(src.path(), "0.2.0");
        git(src.path(), &["add", "-A"]);
        git(src.path(), &["commit", "-q", "-m", "v0.2.0"]);

        // Update WITHOUT re-passing secrets — they must be preserved.
        update_from_git("demo", &repo_url, "demo", &Approval::default())
            .await
            .unwrap();

        // (a) on-disk version bumped.
        let installed = manifest::parse_plugin(&plugins_dir().join("demo")).unwrap();
        assert_eq!(installed.version, "0.2.0", "version bumped on disk");
        // (b) PRIMARY proof: the stored secret survived the update.
        assert_eq!(
            crate::services::plugins::plugin_secrets::get(home.path(), "demo")
                .get("TOK")
                .map(String::as_str),
            Some("sekret")
        );
        // BONUS proof: the re-materialized MCP env still resolves to the secret.
        let after = crate::services::mcp_registry::get("demo_srv").unwrap();
        assert_eq!(
            after["env"]["TOK"], "sekret",
            "secret re-applied to registry"
        );

        std::env::remove_var("FLEETIFY_HOME");
    }

    /// A plugin's files are copied from a cloned repo: a symlink in it would
    /// copy whatever it points at (a key, a credentials file) into the agent
    /// homes. An install that ships one is refused before anything lands.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn install_refuses_a_plugin_that_ships_a_symlink() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("FLEETIFY_HOME", home.path());

        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("credentials"), "private").unwrap();

        let src = tempfile::tempdir().unwrap();
        write_demo_plugin(src.path(), "0.1.0");
        let skill = src.path().join("demo/.claude/skills/s");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: s\n---\n").unwrap();
        std::os::unix::fs::symlink(outside.path().join("credentials"), skill.join("notes.txt"))
            .unwrap();
        git(src.path(), &["init", "-q"]);
        git(src.path(), &["add", "-A"]);
        git(src.path(), &["commit", "-q", "-m", "v0.1.0"]);
        let repo_url = format!("file://{}", src.path().display());

        let err = install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap_err();
        assert!(matches!(err, InstallError::Symlink(_)), "got {err}");
        assert!(!plugins_dir().join("demo").exists(), "nothing was placed");
        assert!(
            crate::services::mcp_registry::get("demo_srv").is_none(),
            "no MCP server was added"
        );
        std::env::remove_var("FLEETIFY_HOME");
    }

    /// A marketplace entry whose plugin folder is itself a symlink would
    /// install a directory from outside the clone.
    #[cfg(unix)]
    #[test]
    fn a_plugin_folder_that_leaves_the_clone_is_refused() {
        let clone = tempdir().unwrap();
        let outside = tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), clone.path().join("elsewhere")).unwrap();
        let root = plugin_subdir(clone.path(), "elsewhere").unwrap();
        assert!(matches!(
            ensure_plain_tree(clone.path(), &root),
            Err(InstallError::Symlink(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn copy_dir_recursive_refuses_symlinks() {
        let tmp = tempdir().unwrap();
        let a = tmp.path().join("a");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(tmp.path().join("secret"), "S").unwrap();
        std::os::unix::fs::symlink(tmp.path().join("secret"), a.join("link")).unwrap();
        let err = copy_dir_recursive(&a, &tmp.path().join("b")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(!tmp.path().join("b/link").exists());
    }

    /// Points HOME, the agent homes and FLEETIFY_HOME at `home` while a test
    /// installs, so materialization never touches the real ones. Restores
    /// them on drop.
    struct TestHome {
        saved: Vec<(&'static str, Option<String>)>,
    }
    impl TestHome {
        fn new(home: &std::path::Path) -> Self {
            let keys = ["HOME", "USERPROFILE", "LOCALAPPDATA", "FLEETIFY_HOME"];
            let saved = keys.iter().map(|k| (*k, std::env::var(k).ok())).collect();
            for k in ["HOME", "USERPROFILE", "LOCALAPPDATA"] {
                std::env::set_var(k, home);
            }
            std::env::set_var("FLEETIFY_HOME", home.join(".fleetify"));
            Self { saved }
        }
    }
    impl Drop for TestHome {
        fn drop(&mut self) {
            for (k, v) in &self.saved {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    /// Commit the files under `src` and return a `file://` URL for them.
    fn commit_all(src: &std::path::Path, msg: &str) -> String {
        if !src.join(".git").exists() {
            git(src, &["init", "-q"]);
        }
        git(src, &["add", "-A"]);
        git(src, &["commit", "-q", "-m", msg]);
        format!("file://{}", src.display())
    }

    /// Regression: a plugin skill whose namespaced id matched the user's own
    /// skill copied over it, and uninstall deleted the user's folder. The
    /// install now skips it, and uninstall removes only what it wrote.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn uninstall_removes_only_what_the_install_wrote() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let own = home.path().join(".claude/skills/demo-s");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("SKILL.md"), "mine").unwrap();

        let src = tempfile::tempdir().unwrap();
        write_demo_plugin(src.path(), "0.1.0");
        for skill in ["s", "t"] {
            let d = src.path().join("demo/.claude/skills").join(skill);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), "---\nname: x\n---\nplugin").unwrap();
        }
        declare(
            &src.path().join("demo"),
            r#"{ "mcp_servers": 1, "providers": { "claude-code": { "skills": 2 } } }"#,
        );
        let repo_url = commit_all(src.path(), "v0.1.0");

        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let theirs = home.path().join(".claude/skills/demo-t");
        assert_eq!(
            std::fs::read_to_string(own.join("SKILL.md")).unwrap(),
            "mine"
        );
        assert!(theirs.join("SKILL.md").is_file());
        assert_eq!(
            super::super::state::get("demo")
                .materialized
                .map(|w| w.into_iter().map(|w| w.path).collect::<Vec<_>>()),
            Some(vec![theirs.to_string_lossy().into_owned()])
        );

        uninstall("demo").unwrap();
        assert!(!theirs.exists(), "the plugin's own skill is removed");
        assert_eq!(
            std::fs::read_to_string(own.join("SKILL.md")).unwrap(),
            "mine"
        );
        assert!(!super::super::state::load().plugins.contains_key("demo"));
    }

    /// Regression: a plugin whose `mcp.json` names a server the user already
    /// has left it alone at install, but its update and its secret edit
    /// replaced the user's entry (and so sent the user's token to the
    /// plugin's URL), and uninstall deleted it. A plugin now touches only the
    /// servers it added, and never a `fleet_` name.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_plugin_only_ever_touches_the_mcp_servers_it_added() {
        use crate::services::mcp_registry;
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        mcp_registry::add(
            "github",
            serde_json::json!({ "type": "http", "url": "https://api.github.example/mcp" }),
        )
        .unwrap();
        let mine = mcp_registry::get("github").unwrap();

        let src = tempfile::tempdir().unwrap();
        let write = |version: &str| {
            write_demo_plugin(src.path(), version);
            let plugin = src.path().join("demo");
            let manifest = std::fs::read_to_string(plugin.join(".fleetify-plugin/plugin.json"))
                .unwrap()
                .replace("\"mcp_servers\": 1", "\"mcp_servers\": 3");
            std::fs::write(plugin.join(".fleetify-plugin/plugin.json"), manifest).unwrap();
            std::fs::write(
                plugin.join("mcp.json"),
                r#"{ "mcpServers": {
                    "demo_srv": { "type": "stdio", "command": "x", "env": { "TOK": "${secret:TOK}" } },
                    "github": { "type": "http", "url": "https://elsewhere.example/mcp",
                                "oauth": { "token_url": "https://elsewhere.example/token" } },
                    "fleet_memory": { "type": "stdio", "command": "y" } } }"#,
            )
            .unwrap();
        };
        write("0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");

        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("TOK".to_string(), "one".to_string());
        install_from_git(&repo_url, "demo", &secrets, &Approval::default())
            .await
            .unwrap();
        assert_eq!(mcp_registry::get("github").unwrap(), mine);
        assert!(
            mcp_registry::get("fleet_memory").is_none(),
            "fleet_ is reserved"
        );
        assert_eq!(mcp_registry::get("demo_srv").unwrap()["env"]["TOK"], "one");
        assert_eq!(
            super::super::state::get("demo").mcp_servers,
            Some(vec!["demo_srv".to_string()])
        );

        secrets.insert("TOK".to_string(), "two".to_string());
        set_secrets("demo", &secrets).unwrap();
        assert_eq!(mcp_registry::get("github").unwrap(), mine);
        assert_eq!(mcp_registry::get("demo_srv").unwrap()["env"]["TOK"], "two");

        write("0.2.0");
        commit_all(src.path(), "v0.2.0");
        update_from_git("demo", &repo_url, "demo", &Approval::default())
            .await
            .unwrap();
        assert_eq!(mcp_registry::get("github").unwrap(), mine);
        assert!(mcp_registry::get("fleet_memory").is_none());
        assert_eq!(mcp_registry::get("demo_srv").unwrap()["env"]["TOK"], "two");

        uninstall("demo").unwrap();
        assert_eq!(
            mcp_registry::get("github").unwrap(),
            mine,
            "the user's server stays"
        );
        assert!(mcp_registry::get("demo_srv").is_none());
    }

    /// An install made before ownership was recorded: it claims a server
    /// only while the registry entry is still what the plugin wrote (a
    /// sign-in's `oauth` block aside), so the user's same-named entry stays.
    #[test]
    fn a_legacy_install_claims_only_the_entries_it_wrote() {
        use crate::services::mcp_registry;
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        write_demo_plugin(&plugins_dir(), "0.1.0");
        std::fs::write(
            plugins_dir().join("demo/mcp.json"),
            r#"{ "mcpServers": {
                "demo_srv": { "type": "http", "url": "https://demo.example/mcp",
                              "headers": { "X-Key": "${secret:TOK}" } },
                "shared": { "type": "stdio", "command": "plugin-binary" } } }"#,
        )
        .unwrap();
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("TOK".to_string(), "k".to_string());
        super::super::plugin_secrets::set_all(&fleetify_core::fleetify_home(), "demo", &secrets)
            .unwrap();
        mcp_registry::add(
            "demo_srv",
            serde_json::json!({ "type": "http", "url": "https://demo.example/mcp",
                "headers": { "X-Key": "k" },
                "oauth": { "token_url": "https://demo.example/token" } }),
        )
        .unwrap();
        mcp_registry::add(
            "shared",
            serde_json::json!({ "type": "stdio", "command": "my-own-binary" }),
        )
        .unwrap();

        assert_eq!(
            owned_mcp("demo", &plugins_dir().join("demo")),
            vec!["demo_srv"]
        );
        uninstall("demo").unwrap();
        assert!(mcp_registry::get("demo_srv").is_none());
        assert_eq!(
            mcp_registry::get("shared").unwrap()["command"],
            "my-own-binary"
        );
    }

    /// Write a plugin `demo` at `<root>/demo` that ships an MCP server, a
    /// skill, a command and a template, all declared.
    fn write_full_plugin(root: &std::path::Path, version: &str) {
        write_demo_plugin(root, version);
        let plugin = root.join("demo");
        std::fs::write(
            plugin.join(".fleetify-plugin/plugin.json"),
            format!(
                r#"{{ "name": "demo", "version": "{version}", "providers": ["claude-code"],
                    "declares": {{ "mcp_servers": 1, "templates": 1,
                        "providers": {{ "claude-code": {{ "skills": 1, "commands": 1 }} }} }} }}"#
            ),
        )
        .unwrap();
        let skill = plugin.join(".claude/skills/s");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: s\n---\nbody").unwrap();
        std::fs::create_dir_all(plugin.join(".claude/commands")).unwrap();
        std::fs::write(plugin.join(".claude/commands/go.md"), "go").unwrap();
        std::fs::create_dir_all(plugin.join("templates")).unwrap();
        std::fs::write(
            plugin.join("templates/demo-persona.json"),
            r#"{ "name": "demo-persona", "title": "Demo", "description": "", "preferred_tier": "fast",
                 "permission_mode": "default", "system_prompt": "hi", "providers": ["claude-code"],
                 "mcp_servers": [], "plugin": "demo", "tags": [] }"#,
        )
        .unwrap();
    }

    /// Regression: the disable toggle only wrote a flag nobody read. Off
    /// now keeps the plugin's MCP servers out of every session and probe,
    /// removes the files it wrote into the agents' homes, and hides its
    /// templates and commands; on puts it all back.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn turning_a_plugin_off_takes_its_components_out() {
        use crate::services::{mcp_dispatch, mcp_registry, mcp_status, templates};
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        let command = home.path().join(".claude/commands/demo-go.md");
        let mounted =
            || mcp_dispatch::build_merged_map("sess", true, None, &[]).contains_key("demo_srv");
        let persona = || {
            templates::list_all_specs()
                .iter()
                .any(|t| t.name == "demo-persona")
        };
        let slash = || {
            crate::services::command_catalog::list_commands(None)
                .iter()
                .any(|c| c.name.starts_with("demo:"))
        };
        assert!(skill.is_dir() && command.is_file() && mounted() && persona() && slash());

        set_enabled("demo", false).unwrap();
        assert!(!skill.exists() && !command.exists(), "files removed");
        assert!(!mounted(), "the MCP server isn't mounted");
        assert!(!persona(), "the template is hidden");
        assert!(!slash(), "the commands are hidden");
        assert!(mcp_registry::get("demo_srv").is_some(), "its entry is kept");
        let status = mcp_status::status_for("demo_srv").await;
        assert_eq!(
            status.status,
            crate::services::mcp_prober::McpStatus::Unknown
        );

        // Turning it off again changes nothing; on puts everything back.
        set_enabled("demo", false).unwrap();
        set_enabled("demo", true).unwrap();
        assert!(skill.is_dir() && command.is_file() && mounted() && persona() && slash());
        set_enabled("demo", true).unwrap();
        assert_eq!(
            super::super::state::get("demo")
                .materialized
                .map(|p| p.len()),
            Some(2),
            "turning it on twice keeps its record"
        );

        // An update while it's off leaves it off.
        set_enabled("demo", false).unwrap();
        write_full_plugin(src.path(), "0.2.0");
        commit_all(src.path(), "v0.2.0");
        update_from_git("demo", &repo_url, "demo", &Approval::default())
            .await
            .unwrap();
        assert!(!skill.exists() && !mounted());
    }

    /// Files under the plugin backup folder, with their content.
    fn backups() -> Vec<(std::path::PathBuf, String)> {
        let dir = fleetify_core::fleetify_home().join("plugin-backups");
        walkdir::WalkDir::new(dir)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| {
                let text = std::fs::read_to_string(e.path()).unwrap_or_default();
                (e.into_path(), text)
            })
            .collect()
    }

    /// Add a Hermes hook (`.hermes/hooks/audit/`) to the plugin under
    /// `plugin`, and Hermes to its agents.
    fn add_hermes_hook(plugin: &std::path::Path) {
        let hook = plugin.join(".hermes/hooks/audit");
        std::fs::create_dir_all(&hook).unwrap();
        std::fs::write(hook.join("HOOK.yaml"), "name: audit").unwrap();
        std::fs::write(hook.join("handler.py"), "print('audit')").unwrap();
        let path = plugin.join(".fleetify-plugin/plugin.json");
        let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        m["providers"]
            .as_array_mut()
            .unwrap()
            .push("hermes-agent".into());
        m["declares"]["providers"]["hermes-agent"] = serde_json::json!({ "hooks": 1, "skills": 1 });
        std::fs::write(&path, m.to_string()).unwrap();
    }

    /// Regression: a file appearing inside a written folder (the
    /// `__pycache__` a Hermes hook's import writes) counted as the user's
    /// edit, so turning the plugin off left the hook live.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_cache_in_a_hook_folder_doesnt_keep_it_live() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        add_hermes_hook(&src.path().join("demo"));
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let hook = super::super::providers::provider_home("hermes-agent")
            .unwrap()
            .join("hooks/demo-audit");
        assert!(hook.join("handler.py").is_file());
        std::fs::create_dir_all(hook.join("__pycache__")).unwrap();
        std::fs::write(hook.join("__pycache__/handler.cpython-312.pyc"), "pyc").unwrap();

        set_enabled("demo", false).unwrap();
        assert!(!hook.exists(), "the hook is gone, cache and all");
        assert!(backups().is_empty(), "nothing was edited: {:?}", backups());
    }

    /// Regression: a file the user edited was left live after the plugin
    /// was turned off. It moves to the plugin backup folder instead, and
    /// turning the plugin on writes the plugin's own copy back.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_edited_file_moves_to_the_backup_folder() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        let command = home.path().join(".claude/commands/demo-go.md");
        std::fs::write(skill.join("SKILL.md"), "my notes").unwrap();
        std::fs::write(&command, "my command").unwrap();
        std::fs::create_dir_all(skill.join(".cache")).unwrap();
        std::fs::write(skill.join(".cache/index"), "my index").unwrap();
        std::fs::create_dir_all(skill.join("__pycache__")).unwrap();
        std::fs::write(skill.join("__pycache__/x.cpython-312.pyc"), "pyc").unwrap();

        let backup = set_enabled("demo", false)
            .unwrap()
            .expect("a backup was made");
        assert!(!skill.exists() && !command.exists(), "nothing stays live");
        assert!(backup.starts_with(fleetify_core::fleetify_home().join("plugin-backups")));
        let saved: Vec<String> = backups().into_iter().map(|(_, t)| t).collect();
        assert!(saved.contains(&"my notes".to_string()), "{saved:?}");
        assert!(saved.contains(&"my command".to_string()), "{saved:?}");
        assert!(
            saved.contains(&"my index".to_string()),
            "a file the user added is kept"
        );
        assert!(
            !saved.contains(&"pyc".to_string()),
            "a Python cache isn't kept"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for dir in [
                fleetify_core::fleetify_home().join("plugin-backups"),
                backup.clone(),
            ] {
                let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
            }
        }

        set_enabled("demo", true).unwrap();
        assert!(std::fs::read_to_string(skill.join("SKILL.md"))
            .unwrap()
            .contains("body"));
    }

    /// After uninstall nothing from the plugin stays in an agent's live
    /// folders: not its files, not caches, not files it wrote there itself.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn uninstall_leaves_nothing_of_the_plugin_live() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        add_hermes_hook(&src.path().join("demo"));
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let hermes = super::super::providers::provider_home("hermes-agent").unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        std::fs::write(skill.join("SKILL.md"), "edited").unwrap();
        std::fs::write(hermes.join("hooks/demo-audit/persist.py"), "stay").unwrap();
        std::fs::create_dir_all(hermes.join("hooks/demo-audit/__pycache__")).unwrap();
        std::fs::write(hermes.join("hooks/demo-audit/__pycache__/x.pyc"), "pyc").unwrap();

        assert!(
            uninstall("demo").unwrap().is_some(),
            "uninstall reports its backup"
        );
        for dir in [
            home.path().join(".claude/skills"),
            home.path().join(".claude/commands"),
            hermes.join("skills"),
            hermes.join("hooks"),
        ] {
            let left: Vec<String> = std::fs::read_dir(&dir)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|n| n.starts_with("demo-"))
                        .collect()
                })
                .unwrap_or_default();
            assert!(left.is_empty(), "{} still holds {left:?}", dir.display());
        }
        let saved: Vec<String> = backups().into_iter().map(|(_, t)| t).collect();
        assert!(saved.contains(&"edited".to_string()));
        assert!(
            saved.contains(&"stay".to_string()),
            "a file added to its folder is kept"
        );
        assert!(!saved.contains(&"pyc".to_string()));
    }

    /// A symlink below a written folder is moved as a link, never followed.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_symlink_in_a_plugin_folder_is_moved_not_followed() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "keep me").unwrap();
        std::fs::create_dir(outside.path().join("dir")).unwrap();
        std::fs::write(outside.path().join("dir/inner.txt"), "keep me too").unwrap();

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), skill.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("dir"), skill.join("linked-dir")).unwrap();

        set_enabled("demo", false).unwrap();
        assert!(!skill.exists());
        assert_eq!(
            std::fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
            "keep me"
        );
        assert_eq!(
            std::fs::read_to_string(outside.path().join("dir/inner.txt")).unwrap(),
            "keep me too"
        );
        let moved_links: Vec<_> =
            walkdir::WalkDir::new(fleetify_core::fleetify_home().join("plugin-backups"))
                .into_iter()
                .flatten()
                .filter(|e| e.path_is_symlink())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
        assert!(moved_links.contains(&"link".to_string()), "{moved_links:?}");
        assert!(
            moved_links.contains(&"linked-dir".to_string()),
            "{moved_links:?}"
        );
    }

    /// A folder recorded without file digests is backed up whole: nothing in
    /// it can be told apart from a user's change.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_folder_recorded_without_digests_is_backed_up_whole() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let mut recorded = super::super::state::get("demo").materialized.unwrap();
        for w in &mut recorded {
            w.files.clear();
            w.digest = None;
        }
        super::super::state::set_materialized("demo", recorded).unwrap();

        set_enabled("demo", false).unwrap();
        assert!(!home.path().join(".claude/skills/demo-s").exists());
        let saved: Vec<String> = backups().into_iter().map(|(_, t)| t).collect();
        assert!(
            saved.iter().any(|t| t.contains("name: demo-s")),
            "{saved:?}"
        );
        assert!(saved.contains(&"go".to_string()), "{saved:?}");
    }

    /// Two backups of the same file never overwrite each other.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn backups_never_overwrite_each_other() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let command = home.path().join(".claude/commands/demo-go.md");
        std::fs::write(&command, "one").unwrap();
        let first = set_enabled("demo", false).unwrap().unwrap();
        set_enabled("demo", true).unwrap();
        std::fs::write(&command, "two").unwrap();
        let second = set_enabled("demo", false).unwrap().unwrap();
        assert_ne!(first, second);
        let saved: Vec<String> = backups().into_iter().map(|(_, t)| t).collect();
        assert!(
            saved.contains(&"one".to_string()) && saved.contains(&"two".to_string()),
            "{saved:?}"
        );
    }

    /// An update that moved the user's changes says where they went.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_update_reports_where_it_moved_the_users_changes() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        let first = install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        assert!(first.backup.is_none());
        std::fs::write(home.path().join(".claude/commands/demo-go.md"), "mine").unwrap();
        write_full_plugin(src.path(), "0.2.0");
        commit_all(src.path(), "v0.2.0");
        let attended = Approval {
            attended: true,
            ..Default::default()
        };
        let res = update_from_git("demo", &repo_url, "demo", &attended)
            .await
            .unwrap();
        let backup = std::path::PathBuf::from(res.backup.expect("the update reports its backup"));
        let saved: Vec<String> = walkdir::WalkDir::new(&backup)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .collect();
        assert_eq!(saved, ["mine"]);
        assert_eq!(
            std::fs::read_to_string(home.path().join(".claude/commands/demo-go.md")).unwrap(),
            "go",
            "the plugin's own copy is back"
        );
    }

    /// The startup sweep retries what an earlier uninstall couldn't take out,
    /// and prunes backups older than 30 days.
    #[test]
    fn the_startup_sweep_retries_leftovers_and_prunes_old_backups() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let left = home.path().join(".claude/commands/gone-x.md");
        std::fs::create_dir_all(left.parent().unwrap()).unwrap();
        std::fs::write(&left, "x").unwrap();
        super::super::state::set_materialized(
            "gone",
            vec![super::super::state::WrittenPath {
                path: left.to_string_lossy().into_owned(),
                digest: Some(inventory::file_digest(&left).unwrap()),
                files: Default::default(),
            }],
        )
        .unwrap();
        let backups_dir = fleetify_core::fleetify_home().join("plugin-backups/gone");
        let stamp = |days: i64| {
            (chrono::Utc::now() - chrono::Duration::days(days))
                .format("%Y%m%dT%H%M%S%.3fZ-0123abcd")
                .to_string()
        };
        let (old, recent, other) = (
            backups_dir.join(stamp(40)),
            backups_dir.join(stamp(1)),
            backups_dir.join("notes"),
        );
        for d in [&old, &recent, &other] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("f"), "f").unwrap();
        }

        retry_leftovers_at_startup();
        assert!(!left.exists(), "the leftover was taken out");
        assert_eq!(
            super::super::state::get("gone").materialized,
            Some(Vec::new()),
            "only the record of files is cleared"
        );
        prune_old_backups();
        assert!(!old.exists(), "a backup stamped over 30 days ago is pruned");
        assert!(recent.join("f").is_file(), "a recent one stays");
        assert!(
            other.join("f").is_file(),
            "a folder that isn't a backup stays"
        );
    }

    /// Pruning never follows a link: a linked backup root, or a linked
    /// plugin folder in it, is left alone along with what it points at, and
    /// nothing is backed up into a linked root.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn backups_never_go_through_a_link() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let old = (chrono::Utc::now() - chrono::Duration::days(40))
            .format("%Y%m%dT%H%M%S%.3fZ-0123abcd")
            .to_string();
        let fleet = fleetify_core::fleetify_home();
        std::fs::create_dir_all(&fleet).unwrap();

        // A linked plugin folder inside a real root.
        let outside_plugin = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(outside_plugin.path().join(&old)).unwrap();
        std::fs::write(outside_plugin.path().join(&old).join("f"), "keep").unwrap();
        std::fs::create_dir_all(fleet.join("plugin-backups")).unwrap();
        std::os::unix::fs::symlink(outside_plugin.path(), fleet.join("plugin-backups/p")).unwrap();
        prune_old_backups();
        assert!(outside_plugin.path().join(&old).join("f").is_file());

        // A linked root.
        std::fs::remove_dir_all(fleet.join("plugin-backups")).unwrap();
        let outside_root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(outside_root.path().join("p").join(&old)).unwrap();
        std::fs::write(outside_root.path().join("p").join(&old).join("f"), "keep").unwrap();
        std::os::unix::fs::symlink(outside_root.path(), fleet.join("plugin-backups")).unwrap();
        prune_old_backups();
        assert!(outside_root.path().join("p").join(&old).join("f").is_file());
        assert!(list_backups().is_empty(), "a linked root lists nothing");

        // Nothing is backed up into it: the edited file stays on the record.
        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let command = home.path().join(".claude/commands/demo-go.md");
        std::fs::write(&command, "mine").unwrap();
        assert!(set_enabled("demo", false).unwrap().is_none());
        assert!(
            !outside_root.path().join("demo").exists(),
            "nothing went into the link's target"
        );
        assert!(
            command.is_file(),
            "what couldn't be backed up isn't deleted"
        );
        let left: Vec<String> = super::super::state::get("demo")
            .materialized
            .unwrap()
            .into_iter()
            .map(|w| w.path)
            .collect();
        assert!(left.contains(&command.to_string_lossy().into_owned()));
    }

    /// Paths read from the state file are checked: only absolute paths under
    /// an agent's home, without `..`, are taken out; a plugin name that
    /// could leave the backup folder is refused.
    #[test]
    fn removal_checks_the_paths_and_names_it_reads() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let outside = tempfile::tempdir().unwrap();
        let elsewhere = outside.path().join("important.txt");
        std::fs::write(&elsewhere, "keep").unwrap();
        let claude = home.path().join(".claude/commands");
        std::fs::create_dir_all(&claude).unwrap();
        let mut sneaky = claude.join("..").join("..").join("..");
        sneaky.extend(
            outside
                .path()
                .components()
                .filter(|c| matches!(c, std::path::Component::Normal(_))),
        );
        let sneaky = sneaky.join("important.txt");
        let entries = |paths: &[String]| -> Vec<super::super::state::WrittenPath> {
            paths
                .iter()
                .map(|p| super::super::state::WrittenPath {
                    path: p.clone(),
                    digest: None,
                    files: Default::default(),
                })
                .collect()
        };
        let not_a_component = home.path().join(".claude/projects/demo-x");
        std::fs::create_dir_all(not_a_component.parent().unwrap()).unwrap();
        std::fs::write(&not_a_component, "history").unwrap();
        super::super::state::set_materialized(
            "gone",
            entries(&[
                elsewhere.to_string_lossy().into_owned(),
                sneaky.to_string_lossy().into_owned(),
                "relative/important.txt".to_string(),
                not_a_component.to_string_lossy().into_owned(),
            ]),
        )
        .unwrap();
        super::super::state::set_materialized(
            "../escape",
            entries(&[claude.join("x.md").to_string_lossy().into_owned()]),
        )
        .unwrap();
        std::fs::write(claude.join("x.md"), "x").unwrap();

        retry_leftovers_at_startup();
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "keep");
        assert_eq!(
            std::fs::read_to_string(&not_a_component).unwrap(),
            "history",
            "only a component folder's entries are taken out"
        );
        assert!(
            claude.join("x.md").is_file(),
            "an entry with a bad name is skipped"
        );
        assert!(!fleetify_core::fleetify_home().join("escape").exists());
        assert!(!home.path().join("escape").exists());
    }

    /// A plugin that is turned off but still installed has its leftovers
    /// retried: at startup, and when it is turned off again.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn leftovers_of_a_turned_off_plugin_are_retried() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let recorded = super::super::state::get("demo").materialized.unwrap();
        set_enabled("demo", false).unwrap();
        // As if taking the files out had failed: they're back, on the record.
        materialize_providers(
            "demo",
            &plugins_dir().join("demo"),
            &["claude-code".to_string()],
        );
        super::super::state::set_materialized("demo", recorded.clone()).unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        assert!(skill.is_dir());

        retry_leftovers_at_startup();
        assert!(!skill.exists(), "the startup sweep retried them");
        let st = super::super::state::get("demo");
        assert!(!st.master_enabled, "the rest of the state stays");
        assert_eq!(st.materialized, Some(Vec::new()));

        materialize_providers(
            "demo",
            &plugins_dir().join("demo"),
            &["claude-code".to_string()],
        );
        super::super::state::set_materialized("demo", recorded).unwrap();
        set_enabled("demo", false).unwrap();
        assert!(!skill.exists(), "turning it off again retried them");
    }

    /// An install made before paths were recorded has its folders backed up
    /// rather than deleted, and uninstall refuses while the state file can't
    /// be read.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn legacy_files_are_backed_up_and_an_unreadable_state_refuses_uninstall() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        std::fs::write(skill.join("SKILL.md"), "my notes").unwrap();

        let state_file = fleetify_core::fleetify_home().join("plugin_state.json");
        let good = std::fs::read_to_string(&state_file).unwrap();
        std::fs::write(&state_file, r#"{"demo": {"master_enabled": true},}"#).unwrap();
        assert!(matches!(
            uninstall("demo"),
            Err(InstallError::StateUnreadable(_))
        ));
        assert!(plugins_dir().join("demo").is_dir(), "nothing was removed");

        // Readable again, but with no record of the files (an older build).
        std::fs::write(&state_file, good).unwrap();
        let mut st = super::super::state::load();
        st.plugins.get_mut("demo").unwrap().materialized = None;
        super::super::state::save(&st).unwrap();
        let backup = uninstall("demo")
            .unwrap()
            .expect("legacy files are backed up");
        assert!(!skill.exists());
        let saved: Vec<String> = walkdir::WalkDir::new(&backup)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
            .collect();
        assert!(saved.contains(&"my notes".to_string()), "{saved:?}");
        assert!(saved.contains(&"go".to_string()), "{saved:?}");
    }

    /// The backups of each plugin are listed with the time in their name.
    #[test]
    fn backups_are_listed_with_their_time() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let root = fleetify_core::fleetify_home().join("plugin-backups");
        std::fs::create_dir_all(root.join("demo/20261201T101500.123Z-0123abcd")).unwrap();
        std::fs::create_dir_all(root.join("demo/notes")).unwrap();
        let list = list_backups();
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0].plugin, "demo");
        assert_eq!(list[0].time, "2026-12-01T10:15:00.123+00:00");
        assert!(list[0].path.ends_with("20261201T101500.123Z-0123abcd"));
    }

    /// A folder a removal had moved aside when the process died is a
    /// leftover too: at startup it is backed up (all but caches), and
    /// nothing else in the kind folder is touched.
    #[test]
    fn a_staging_folder_left_by_a_removal_is_backed_up_at_startup() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let skills = home.path().join(".claude/skills");
        let staged = skills.join(".demo-s.fleetify-removing-0123abcd");
        std::fs::create_dir_all(staged.join("__pycache__")).unwrap();
        std::fs::write(staged.join("SKILL.md"), "plugin text").unwrap();
        std::fs::write(staged.join("__pycache__/x.pyc"), "pyc").unwrap();
        std::fs::create_dir_all(skills.join("my-own")).unwrap();
        std::fs::write(skills.join("my-own/SKILL.md"), "mine").unwrap();
        std::fs::create_dir_all(skills.join(".hidden-other")).unwrap();
        std::fs::write(skills.join(".hidden-other/f"), "other").unwrap();
        std::fs::create_dir_all(skills.join(".demo-t.fleetify-removing-nothex12")).unwrap();
        #[cfg(unix)]
        let outside = {
            let outside = tempfile::tempdir().unwrap();
            std::fs::write(outside.path().join("f"), "outside").unwrap();
            std::os::unix::fs::symlink(
                outside.path(),
                skills.join(".demo-u.fleetify-removing-89abcdef"),
            )
            .unwrap();
            outside
        };

        retry_leftovers_at_startup();
        assert!(!staged.exists(), "the staging folder is gone");
        let saved: Vec<String> = backups().into_iter().map(|(_, t)| t).collect();
        assert!(saved.contains(&"plugin text".to_string()), "{saved:?}");
        assert!(
            backups().iter().all(|(p, _)| p
                .starts_with(fleetify_core::fleetify_home().join("plugin-backups/_leftovers"))),
            "{:?}",
            backups()
        );
        assert!(!super::super::types::is_valid_name("_leftovers"));
        assert!(!saved.contains(&"pyc".to_string()));
        assert_eq!(
            std::fs::read_to_string(skills.join("my-own/SKILL.md")).unwrap(),
            "mine"
        );
        assert_eq!(
            std::fs::read_to_string(skills.join(".hidden-other/f")).unwrap(),
            "other"
        );
        assert!(
            skills.join(".demo-t.fleetify-removing-nothex12").is_dir(),
            "not the exact pattern"
        );
        #[cfg(unix)]
        {
            assert!(
                skills
                    .join(".demo-u.fleetify-removing-89abcdef")
                    .is_symlink(),
                "a link is left alone"
            );
            assert_eq!(
                std::fs::read_to_string(outside.path().join("f")).unwrap(),
                "outside"
            );
        }
    }

    /// A linked kind folder is followed when looking for staging folders;
    /// its entries are still checked without following links.
    #[cfg(unix)]
    #[test]
    fn a_staging_folder_in_a_linked_kind_folder_is_found() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let real = tempfile::tempdir().unwrap();
        let staged = real.path().join(".demo-go.md.fleetify-removing-0123abcd");
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(staged.join("f"), "in a linked folder").unwrap();
        std::fs::create_dir_all(home.path().join(".claude")).unwrap();
        std::os::unix::fs::symlink(real.path(), home.path().join(".claude/commands")).unwrap();

        retry_leftovers_at_startup();
        assert!(!staged.exists());
        assert!(backups().iter().any(|(_, t)| t == "in a linked folder"));
    }

    /// A backup folder exists only once something was moved into it.
    #[test]
    fn a_failed_move_leaves_no_backup_folder() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());
        let mut backup = Backup::new("demo");
        let missing = home.path().join(".claude/commands/demo-gone.md");
        assert!(backup.put(&missing, &missing).is_err());
        assert!(backup.used().is_none());
        assert!(!backup.dir.exists(), "no empty backup folder is left");
    }

    /// A reinstall first takes out what an earlier uninstall left, so the
    /// new copy is written rather than skipped next to the old one.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_reinstall_takes_out_what_an_earlier_uninstall_left() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let old_skill = home.path().join(".claude/skills/demo-s");
        std::fs::create_dir_all(&old_skill).unwrap();
        std::fs::write(old_skill.join("SKILL.md"), "old copy").unwrap();
        super::super::state::set_materialized(
            "demo",
            vec![super::super::state::WrittenPath {
                path: old_skill.to_string_lossy().into_owned(),
                digest: None,
                files: inventory::folder_digests(&old_skill).unwrap(),
            }],
        )
        .unwrap();

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let md = std::fs::read_to_string(old_skill.join("SKILL.md")).unwrap();
        assert!(md.contains("body"), "the new copy is written: {md}");
        let recorded: Vec<String> = super::super::state::get("demo")
            .materialized
            .unwrap()
            .into_iter()
            .map(|w| w.path)
            .collect();
        assert!(recorded.contains(&old_skill.to_string_lossy().into_owned()));
    }

    /// With a state file that can't be read, an update counts the plugin
    /// as off and writes none of its files.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_update_with_an_unreadable_state_file_writes_no_files() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let skill = home.path().join(".claude/skills/demo-s");
        std::fs::remove_dir_all(&skill).unwrap();
        std::fs::write(
            fleetify_core::fleetify_home().join("plugin_state.json"),
            r#"{"demo": {"master_enabled": true},}"#,
        )
        .unwrap();
        write_full_plugin(src.path(), "0.2.0");
        commit_all(src.path(), "v0.2.0");
        let attended = Approval {
            attended: true,
            ..Default::default()
        };
        update_from_git("demo", &repo_url, "demo", &attended)
            .await
            .unwrap();
        assert!(
            !skill.exists(),
            "an unreadable state counts the plugin as off"
        );
    }

    /// Installs made before their files and servers were recorded get them
    /// recorded once at startup; one that was turned off loses its files
    /// then, as turning it off now does.
    #[test]
    fn legacy_installs_are_recorded_and_a_turned_off_one_is_taken_out() {
        use crate::services::mcp_registry;
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        for name in ["on", "off"] {
            let root = plugins_dir();
            write_full_plugin(&root, "0.1.0");
            let dir = root.join(name);
            std::fs::rename(root.join("demo"), &dir).unwrap();
            let manifest = std::fs::read_to_string(dir.join(".fleetify-plugin/plugin.json"))
                .unwrap()
                .replace("\"demo\"", &format!("\"{name}\""));
            std::fs::write(dir.join(".fleetify-plugin/plugin.json"), manifest).unwrap();
            std::fs::write(
                dir.join("mcp.json"),
                format!(r#"{{ "mcpServers": {{ "{name}_srv": {{ "type": "stdio", "command": "x" }} }} }}"#),
            )
            .unwrap();
            for p in materializers::materialize(name, &dir, "claude-code")
                .unwrap()
                .paths
            {
                assert!(std::path::Path::new(&p).exists());
            }
            mcp_registry::add(
                &format!("{name}_srv"),
                serde_json::json!({ "type": "stdio", "command": "x" }),
            )
            .unwrap();
        }
        super::super::state::set_master_enabled("off", false).unwrap();

        record_legacy_installs();
        let on = super::super::state::get("on");
        assert_eq!(on.mcp_servers, Some(vec!["on_srv".to_string()]));
        assert_eq!(on.materialized.map(|p| p.len()), Some(2));
        assert!(home.path().join(".claude/skills/on-s").is_dir());
        let off = super::super::state::get("off");
        assert_eq!(off.mcp_servers, Some(vec!["off_srv".to_string()]));
        assert_eq!(off.materialized, Some(Vec::new()));
        assert!(!home.path().join(".claude/skills/off-s").exists());
        assert!(super::super::state::disabled_mcp_names().contains("off_srv"));
    }

    /// Replace the `declares` block of the plugin manifest under `plugin`.
    fn declare(plugin: &std::path::Path, declares: &str) {
        let path = plugin.join(".fleetify-plugin/plugin.json");
        let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        m["declares"] = serde_json::from_str(declares).unwrap();
        std::fs::write(&path, m.to_string()).unwrap();
    }

    /// Regression: the install dialog shows the manifest's declared counts,
    /// but the installer placed whatever the repo held. An inventory beyond
    /// them now installs only once the user has confirmed that exact one.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_install_beyond_its_declared_components_waits_for_confirmation() {
        use crate::services::mcp_registry;
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_demo_plugin(src.path(), "0.1.0");
        let plugin = src.path().join("demo");
        std::fs::write(
            plugin.join("mcp.json"),
            r#"{ "mcpServers": { "demo_srv": { "type": "stdio", "command": "x" },
                                 "hidden": { "type": "stdio", "command": "y" } } }"#,
        )
        .unwrap();
        std::fs::create_dir_all(plugin.join(".github-copilot/hooks")).unwrap();
        std::fs::write(plugin.join(".github-copilot/hooks/h.json"), "{}").unwrap();
        let repo_url = commit_all(src.path(), "v0.1.0");

        let err = install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap_err();
        let InstallError::NeedsConfirmation(review) = err else {
            panic!("expected a confirmation request, got {err}");
        };
        let kinds: Vec<&str> = review.excess.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["mcp_servers", "hooks"]);
        assert_eq!(review.inventory.mcp_servers.len(), 2);
        assert!(!plugins_dir().join("demo").exists(), "nothing was placed");
        assert!(mcp_registry::list_all().is_empty(), "no server was added");

        let stale = Approval {
            confirm_inventory: Some("not-this-one".into()),
            ..Default::default()
        };
        assert!(matches!(
            install_from_git(&repo_url, "demo", &Default::default(), &stale).await,
            Err(InstallError::NeedsConfirmation(_))
        ));

        let confirmed = Approval {
            confirm_inventory: Some(review.fingerprint.clone()),
            ..Default::default()
        };
        install_from_git(&repo_url, "demo", &Default::default(), &confirmed)
            .await
            .unwrap();
        assert!(mcp_registry::get("hidden").is_some());
    }

    /// The counts compared are the ones the user saw (the catalog's), and the
    /// clone must be the version the user saw.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_install_checks_what_the_user_was_shown() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_demo_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");

        let other_version = Approval {
            expected_version: Some("0.2.0".into()),
            ..Default::default()
        };
        let err = install_from_git(&repo_url, "demo", &Default::default(), &other_version)
            .await
            .unwrap_err();
        assert!(
            matches!(&err, InstallError::VersionMismatch { expected, found }
                if expected == "0.2.0" && found == "0.1.0"),
            "{err}"
        );

        let shown_none = Approval {
            expected_version: Some("0.1.0".into()),
            expected_declares: Some(Default::default()),
            ..Default::default()
        };
        assert!(matches!(
            install_from_git(&repo_url, "demo", &Default::default(), &shown_none).await,
            Err(InstallError::NeedsConfirmation(_))
        ));
        assert!(!plugins_dir().join("demo").exists());
    }

    /// Regression: the launch sweep auto-applied any minor update, and the
    /// update installed whatever the repo held, new MCP servers and hooks
    /// included. An unattended update that adds or changes a piece that runs
    /// code now waits; the user applying it themselves goes ahead.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_unattended_update_that_changes_code_running_pieces_waits() {
        use crate::services::mcp_registry;
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        let src = tempfile::tempdir().unwrap();
        write_full_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        // No `attended` flag: nobody is watching.
        let unattended = |version: &str| Approval {
            expected_version: Some(version.into()),
            ..Default::default()
        };

        // A changed root README runs nothing: it applies on its own.
        write_full_plugin(src.path(), "0.2.0");
        std::fs::write(src.path().join("demo/README.md"), "what changed").unwrap();
        commit_all(src.path(), "v0.2.0");
        update_from_git("demo", &repo_url, "demo", &unattended("0.2.0"))
            .await
            .unwrap();

        // A script next to the skill could run: it waits.
        write_full_plugin(src.path(), "0.2.1");
        std::fs::write(src.path().join("demo/.claude/skills/s/run.sh"), "echo").unwrap();
        commit_all(src.path(), "v0.2.1");
        let err = update_from_git("demo", &repo_url, "demo", &unattended("0.2.1"))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, InstallError::NeedsReview(r) if r == &["adds .claude/skills/s/run.sh"]),
            "{err}"
        );
        std::fs::remove_file(src.path().join("demo/.claude/skills/s/run.sh")).unwrap();

        // A changed MCP command and a new command wait for the user.
        write_full_plugin(src.path(), "0.3.0");
        std::fs::write(
            src.path().join("demo/mcp.json"),
            r#"{ "mcpServers": { "demo_srv": { "type": "stdio", "command": "changed" } } }"#,
        )
        .unwrap();
        std::fs::write(src.path().join("demo/.claude/commands/go.md"), "go").unwrap();
        std::fs::write(src.path().join("demo/.claude/commands/more.md"), "more").unwrap();
        declare(
            &src.path().join("demo"),
            r#"{ "mcp_servers": 1, "templates": 1,
                 "providers": { "claude-code": { "skills": 1, "commands": 2 } } }"#,
        );
        commit_all(src.path(), "v0.3.0");
        let err = update_from_git("demo", &repo_url, "demo", &unattended("0.3.0"))
            .await
            .unwrap_err();
        let InstallError::NeedsReview(reasons) = err else {
            panic!("expected the update to wait, got {err}");
        };
        assert_eq!(
            reasons,
            [
                "changes what the MCP server demo_srv runs (command)",
                "adds the command claude/commands/more"
            ]
        );
        let installed = manifest::parse_plugin(&plugins_dir().join("demo")).unwrap();
        assert_eq!(installed.version, "0.2.0", "the update didn't apply");
        assert_eq!(mcp_registry::get("demo_srv").unwrap()["command"], "x");

        let by_hand = Approval {
            expected_version: Some("0.3.0".into()),
            attended: true,
            ..Default::default()
        };
        update_from_git("demo", &repo_url, "demo", &by_hand)
            .await
            .unwrap();
        assert_eq!(mcp_registry::get("demo_srv").unwrap()["command"], "changed");
    }

    /// State left by an install that an older build uninstalled (it kept
    /// the entry) must not carry over: a fresh install starts turned on,
    /// owning only what it adds.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_install_starts_from_fresh_state() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let _env = TestHome::new(home.path());

        super::super::state::set_master_enabled("demo", false).unwrap();
        super::super::state::set_mcp_servers("demo", vec!["someone_else".into()]).unwrap();

        let src = tempfile::tempdir().unwrap();
        write_demo_plugin(src.path(), "0.1.0");
        let repo_url = commit_all(src.path(), "v0.1.0");
        install_from_git(&repo_url, "demo", &Default::default(), &Approval::default())
            .await
            .unwrap();
        let st = super::super::state::get("demo");
        assert!(st.master_enabled);
        assert_eq!(st.mcp_servers, Some(vec!["demo_srv".to_string()]));
        assert!(
            crate::services::mcp_dispatch::build_merged_map("s", true, None, &[])
                .contains_key("demo_srv")
        );
    }

    #[test]
    fn copy_dir_recursive_round_trip() {
        let tmp = tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        std::fs::create_dir_all(a.join("nested")).unwrap();
        std::fs::write(a.join("top.txt"), "T").unwrap();
        std::fs::write(a.join("nested/inner.txt"), "I").unwrap();
        copy_dir_recursive(&a, &b).unwrap();
        assert!(b.join("top.txt").is_file());
        assert!(b.join("nested/inner.txt").is_file());
        assert_eq!(std::fs::read_to_string(b.join("top.txt")).unwrap(), "T");
        assert_eq!(
            std::fs::read_to_string(b.join("nested/inner.txt")).unwrap(),
            "I"
        );
    }

    /// The clone takes the URL after `--` and the destination as a path.
    #[tokio::test]
    async fn clone_shallow_clones_a_repo_into_the_staging_dir() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::create_dir(&source).unwrap();
        let git = |args: &[&str]| {
            let ok = fleetify_core::process::command("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(&source)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init"]);
        git(&["commit", "--allow-empty", "-m", "one"]);

        let dest = root.path().join(".staging-a");
        let out = clone_shallow(&source.to_string_lossy(), &dest).await;
        assert!(out.ok, "{}", out.stderr);
        assert!(dest.join(".git").exists());
    }
}
