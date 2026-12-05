//! Where a clone lives: the folder name and key of a URL, and whether a
//! folder already holds that remote.

use super::*;

fn repo_name_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").expect("REPO_NAME_RE"))
}

/// One folder name of a clone's path, made from a piece of a URL: any
/// non-`[A-Za-z0-9._-]` char replaced with `-`, then leading dots and dashes
/// and trailing dashes dropped. `None` when nothing is left. So no part of a
/// URL becomes `.` or `..`, which would climb out of the clones root, or a
/// dot-leading name such as `.git`, which would put a clone inside another
/// clone's git folder.
fn folder_name(raw: &str) -> Option<String> {
    let safe = repo_name_re().replace_all(raw, "-");
    let trimmed = safe.trim_start_matches(['.', '-']).trim_end_matches('-');
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Pull a sane folder name out of a git URL — last path segment with
/// `.git` stripped, then made a plain folder name ([`folder_name`]), or
/// `repo` when nothing usable is left.
pub fn repo_name_from_url(url: &str) -> String {
    let cleaned = url.trim().trim_end_matches('/');
    let cleaned = cleaned.strip_suffix(".git").unwrap_or(cleaned);
    let last = cleaned.rsplit(['/', ':']).next().unwrap_or("");
    folder_name(last).unwrap_or_else(|| "repo".to_string())
}

/// Map a git URL to a stable, collision-free relative directory key
/// `<host>/<owner>/<repo>`. Falls back to the safe leaf name (via
/// `repo_name_from_url`) when host/owner can't be parsed, so the result
/// is never empty and never escapes the clones root: every part of it is a
/// plain folder name ([`folder_name`]), and parts with nothing usable left,
/// `.` and `..` among them, are dropped.
///
/// Without this, `repo_name_from_url`'s bare-leaf key collides whenever
/// two different repos share a leaf name (`team-a/api` vs `team-b/api`),
/// which — now that clones are reused across sessions — would silently
/// attach the second session to the first's unrelated clone.
pub fn clone_dir_key(url: &str) -> String {
    let raw = url.trim().trim_end_matches('/');
    let raw = raw.strip_suffix(".git").unwrap_or(raw);

    // Normalise the three common forms to "<host>/<path>":
    //   https://host/owner/repo  ·  ssh://git@host/owner/repo
    //   git@host:owner/repo  (scp-like)
    let host_and_path: Option<(String, String)> = if let Some(rest) = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .or_else(|| raw.strip_prefix("ssh://"))
    {
        let rest = rest.rsplit('@').next().unwrap_or(rest); // drop user@
        let mut it = rest.splitn(2, '/');
        match (it.next(), it.next()) {
            (Some(h), Some(p)) if !h.is_empty() && !p.is_empty() => {
                Some((h.to_string(), p.to_string()))
            }
            _ => None,
        }
    } else if let Some(rest) = raw.split_once('@').map(|(_, r)| r) {
        // scp-like: git@host:owner/repo
        rest.split_once(':').and_then(|(h, p)| {
            if h.is_empty() || p.is_empty() {
                None
            } else {
                Some((h.to_string(), p.trim_start_matches('/').to_string()))
            }
        })
    } else {
        None
    };

    let Some((host, path)) = host_and_path else {
        return repo_name_from_url(url);
    };
    let safe_path: Vec<String> = path.split('/').filter_map(folder_name).collect();
    match folder_name(&host.to_ascii_lowercase()) {
        Some(safe_host) if !safe_path.is_empty() => {
            format!("{safe_host}/{}", safe_path.join("/"))
        }
        _ => repo_name_from_url(url),
    }
}

/// A remote URL as the user gave it, trimmed. One that starts with `-`
/// would reach git as an option rather than a repository, so it's refused
/// before git runs; every call also ends git's options with `--`.
pub(super) fn remote_url(url: &str) -> Result<&str, CloneError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(CloneError::Failed("Empty URL".into()));
    }
    if url.starts_with('-') {
        return Err(CloneError::Failed(
            "A repository URL can't start with '-'".into(),
        ));
    }
    Ok(url)
}

/// The folder for the clone keyed `key` ([`clone_dir_key`]) under `root`,
/// with the folders above it created. Refused unless every part of `key` is
/// a plain folder name, and unless every folder on the way that already
/// exists is a real folder: a symlink there, one a cloned repo carries for
/// example, could point anywhere. The clone's own folder is left for git to
/// make; one that exists must be a real folder too.
pub(super) fn prepare_clone_path(root: &Path, key: &str) -> Result<PathBuf, CloneError> {
    let parts: Vec<&str> = key.split('/').collect();
    let plain =
        |part: &&str| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']);
    if !parts.iter().all(plain) {
        return Err(CloneError::Failed(format!(
            "Can't make a clone folder named {key:?}"
        )));
    }
    std::fs::create_dir_all(root)
        .map_err(|e| CloneError::Failed(format!("Can't create {}: {e}", root.to_string_lossy())))?;
    // The clones hold their remotes' URLs and whatever the repos carry.
    if let Err(e) =
        fleetify_core::private_fs::restrict_dir(root, fleetify_core::private_fs::Links::Skip)
    {
        tracing::warn!(target: "clone", root = %root.to_string_lossy(), "can't make the clones folder private: {e}");
    }
    let mut path = root.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(CloneError::Failed(format!(
                    "{} is a symlink, so no clone goes there",
                    path.to_string_lossy()
                )));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(CloneError::Failed(format!(
                    "{} is not a folder",
                    path.to_string_lossy()
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if i + 1 < parts.len() {
                    std::fs::create_dir(&path).map_err(|e| {
                        CloneError::Failed(format!("Can't create {}: {e}", path.to_string_lossy()))
                    })?;
                }
            }
            Err(e) => {
                return Err(CloneError::Failed(format!(
                    "Can't check {}: {e}",
                    path.to_string_lossy()
                )));
            }
        }
    }
    Ok(path)
}

/// What a clone folder holds for a URL ([`folder_holds`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Holds {
    /// Nothing: no folder, or an empty one. Clone into it.
    Vacant,
    /// The URL's clone. Fetch in it.
    Clone,
    /// Something else: another repo, or a folder that isn't a repo's top.
    Other,
}

/// What `path` holds for `url`: nothing, its clone (the top of a repo whose
/// `origin` is `url`, however spelled), or something else.
pub(super) async fn folder_holds(path: &Path, url: &str) -> Holds {
    match std::fs::read_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Holds::Vacant,
        Ok(mut entries) => {
            if entries.next().is_none() {
                return Holds::Vacant;
            }
        }
        Err(_) => {}
    }
    let top_args = ["rev-parse", "--show-toplevel"];
    let (rc, top, _) = run(
        fleetify_core::git::tokio_command(Some(path), &top_args).await,
        30,
    )
    .await;
    let same_folder = rc == 0
        && fleetify_core::canonicalize_or_keep(Path::new(top.trim()))
            == fleetify_core::canonicalize_or_keep(path);
    if !same_folder {
        return Holds::Other;
    }
    let url_args = ["config", "--get", "remote.origin.url"];
    let (rc, origin, _) = run(
        fleetify_core::git::tokio_command(Some(path), &url_args).await,
        30,
    )
    .await;
    if rc == 0 && remote_identity(&origin) == remote_identity(url) {
        Holds::Clone
    } else {
        Holds::Other
    }
}

/// A remote URL reduced to what names the repository: no credentials, no
/// `.git` or trailing slash, the scheme and host in lower case, and the scp
/// form (`git@host:owner/repo`) written as `ssh://host/owner/repo`.
fn remote_identity(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    let u = u.strip_suffix(".git").unwrap_or(u).trim_end_matches('/');
    if let Some((scheme, rest)) = u.split_once("://") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit('@').next().unwrap_or(authority);
        format!(
            "{}://{}/{path}",
            scheme.to_ascii_lowercase(),
            host.to_ascii_lowercase()
        )
    } else if let Some((user_host, path)) = u.split_once(':') {
        let host = user_host.rsplit('@').next().unwrap_or(user_host);
        format!("ssh://{}/{path}", host.to_ascii_lowercase())
    } else {
        u.to_string()
    }
}

/// Eight hex characters of the SHA-256 of `url`'s [`remote_identity`]:
/// what tells apart two repos whose keys are the same folder.
fn url_hash(url: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(remote_identity(url).as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The folder to clone `url` into, or to fetch in when its clone is there:
/// `root/<key>` ([`clone_dir_key`]) unless that holds another repo (two
/// URLs can share a key, `org/.github` and `org/github` for one), then
/// `root/<key>-<hash of the URL>`. Refused when that holds another repo too.
pub(super) async fn clone_dir_for(root: &Path, url: &str) -> Result<PathBuf, CloneError> {
    let key = clone_dir_key(url);
    let path = prepare_clone_path(root, &key)?;
    if folder_holds(&path, url).await != Holds::Other {
        return Ok(path);
    }
    let own = prepare_clone_path(root, &format!("{key}-{}", url_hash(url)))?;
    if folder_holds(&own, url).await != Holds::Other {
        return Ok(own);
    }
    Err(CloneError::Failed(format!(
        "{} and {} hold other repositories; move one of them and retry",
        path.to_string_lossy(),
        own.to_string_lossy()
    )))
}
