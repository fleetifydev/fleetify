//! The backup folders take-outs leave, retrying leftovers at startup, and
//! pruning old backups.

use super::*;

pub(super) fn backups_root() -> PathBuf {
    fleetify_core::fleetify_home().join("plugin-backups")
}

/// Make `dir` a real folder for this user only: create it if missing, and
/// refuse a link or anything else that isn't a folder, so nothing is created
/// or changed through one.
pub(super) fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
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
pub(super) fn retry_leftovers(
    install_id: &str,
    left: Vec<super::super::state::WrittenPath>,
) -> Option<PathBuf> {
    let out = take_out_all(install_id, left);
    if let Err(e) = super::super::state::set_materialized(install_id, out.left) {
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
    for (id, st) in super::super::state::load().plugins {
        if !super::super::types::is_valid_name(&id) {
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
    use super::super::providers::{provider_home, COMPONENT_PROVIDERS};
    // Never a valid plugin name, so no plugin's backups share it.
    let mut backup = Backup::new("_leftovers");
    let no_digests = super::super::state::WrittenPath {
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
