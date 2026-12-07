//! Taking a plugin's written files back out of the agent homes, with a
//! backup of each one.

use super::*;

/// Record the paths an install wrote, each with a digest of every file it
/// wrote, plus `keep`: earlier paths not yet removed.
pub(super) fn record_materialized(
    install_id: &str,
    paths: Vec<String>,
    keep: Vec<super::super::state::WrittenPath>,
) {
    let mut written: Vec<super::super::state::WrittenPath> = paths
        .into_iter()
        .map(|path| {
            let p = std::path::Path::new(&path);
            if p.is_dir() {
                super::super::state::WrittenPath {
                    files: inventory::folder_digests(p).unwrap_or_default(),
                    digest: None,
                    path,
                }
            } else {
                super::super::state::WrittenPath {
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
    if let Err(e) = super::super::state::set_materialized(install_id, written) {
        tracing::warn!(target: "plugins.installer", "recording {install_id}'s files failed: {e}");
    }
}

/// What taking an install's files out left behind: the paths it couldn't
/// take out (kept on the record for a retry), and the backup folder it
/// moved the user's files to, if it moved any.
pub(super) struct TakenOut {
    pub(super) left: Vec<super::super::state::WrittenPath>,
    pub(super) backup: Option<PathBuf>,
}

/// Take what this install wrote out of the agents' homes, so none of it
/// stays live: files it wrote that still match their digest are deleted, as
/// are Python caches; everything else (a file it wrote that has since
/// changed, a file added to its folders, anything recorded without a
/// digest) moves to a backup folder under the Fleetify home. For an install
/// made before paths were recorded, the paths its files would write are
/// taken out with no digests, so whatever is there is backed up.
pub(super) fn remove_materialized(install_id: &str, install_path: &std::path::Path) -> TakenOut {
    let written = match super::super::state::get(install_id).materialized {
        Some(written) => written,
        None => legacy_paths(install_path),
    };
    take_out_all(install_id, written)
}

/// The paths a legacy install's files would write that exist, with no
/// digests.
fn legacy_paths(install_path: &std::path::Path) -> Vec<super::super::state::WrittenPath> {
    let Ok(old) = manifest::parse_installed(install_path) else {
        return Vec::new();
    };
    old.providers
        .iter()
        .filter_map(|p| materializers::planned_paths(&old.name, install_path, p).ok())
        .flat_map(|r| r.paths)
        .filter(|p| std::fs::symlink_metadata(p).is_ok())
        .map(|path| super::super::state::WrittenPath {
            path,
            digest: None,
            files: Default::default(),
        })
        .collect()
}

/// The folders of an agent's home that plugin components are written into.
pub(super) const KIND_FOLDERS: &[&str] = &[
    "skills", "commands", "prompts", "agents", "hooks", "plugins",
];

/// Whether a recorded path may be taken out. The record is read from a file
/// on disk, so it is checked: an absolute path, without `..`, exactly where
/// a plugin's component goes (`<agent home>/<kind folder>/<name>`).
fn removable(path: &std::path::Path) -> bool {
    use super::super::providers::{provider_home, COMPONENT_PROVIDERS};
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

pub(super) fn take_out_all(
    install_id: &str,
    written: Vec<super::super::state::WrittenPath>,
) -> TakenOut {
    // The name becomes a folder under the backups: refuse one that could
    // leave it (the record is read from a file on disk).
    if !super::super::types::is_valid_name(install_id) {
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
pub(super) fn staging_name(path: &std::path::Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let id = uuid::Uuid::new_v4().simple().to_string();
    path.with_file_name(format!(".{name}.fleetify-removing-{}", &id[..8]))
}

fn take_out(w: &super::super::state::WrittenPath, backup: &mut Backup) -> std::io::Result<()> {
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
pub(super) fn back_up_folder(
    w: &super::super::state::WrittenPath,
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
pub(super) struct Backup {
    pub(super) dir: PathBuf,
    pub(super) created: bool,
}

pub(super) const STAMP_FORMAT: &str = "%Y%m%dT%H%M%S%.3fZ";

impl Backup {
    pub(super) fn new(install_id: &str) -> Self {
        let stamp = chrono::Utc::now().format(STAMP_FORMAT);
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self {
            dir: backups_root()
                .join(install_id)
                .join(format!("{stamp}-{}", &id[..8])),
            created: false,
        }
    }

    pub(super) fn used(&self) -> Option<PathBuf> {
        self.created.then(|| self.dir.clone())
    }

    /// Move `item` (a file or a link, never followed) into the backup, kept
    /// under the absolute path `as_path`.
    pub(super) fn put(
        &mut self,
        item: &std::path::Path,
        as_path: &std::path::Path,
    ) -> std::io::Result<()> {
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
