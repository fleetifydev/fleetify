//! Faithful port of `app/services/clone.py`. Clones a git URL under
//! `~/.fleetify/clones/<repo>/` (or fetches if already present) and
//! returns the absolute path + current branch. The session toolbar's
//! source picker calls this when the user pastes a git URL instead of
//! browsing for a local folder.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    #[error("{0}")]
    Failed(String),
}

fn clones_root() -> PathBuf {
    fleetify_core::fleetify_home().join("clones")
}

/// The user's GitHub OAuth access token, pushed in-process by the Tauri shell
/// (it owns the keychain; the token never crosses to the renderer). Used to
/// clone PRIVATE github.com repos — without it, `git clone https://github.com/…`
/// of a private repo fails with "could not read Username … Device not
/// configured". `None` ⇒ unauthenticated clone (public repos / system creds).
static GITHUB_TOKEN: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Set (or clear) the GitHub clone token. Called by the shell at startup and
/// after the user links / refreshes / disconnects GitHub.
pub fn set_github_token(token: Option<String>) {
    if let Ok(mut g) = GITHUB_TOKEN.write() {
        *g = token.filter(|t| !t.is_empty());
    }
}

/// Rewrite an `https://github.com/owner/repo[.git]` URL to embed the token as
/// `https://x-access-token:<token>@github.com/owner/repo.git` so the clone (and
/// later fetches via the stored remote) authenticate. Non-github / non-https /
/// already-credentialed URLs, or no token on file, are returned unchanged.
fn inject_github_token(url: &str) -> String {
    let token = match GITHUB_TOKEN.read().ok().and_then(|g| g.clone()) {
        Some(t) => t,
        None => return url.to_string(),
    };
    // Only plain https github.com URLs without existing credentials.
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return url.to_string();
    };
    if url.contains('@') {
        return url.to_string();
    }
    format!("https://x-access-token:{token}@github.com/{rest}")
}

/// Replace any embedded token in an error string so it never reaches logs / UI.
fn redact_token(text: &str) -> String {
    match GITHUB_TOKEN.read().ok().and_then(|g| g.clone()) {
        Some(t) if !t.is_empty() => text.replace(&t, "***"),
        _ => text.to_string(),
    }
}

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

/// Run `git <args>` with the given cwd, returning `(rc, stdout, stderr)`.
/// Times out at `timeout_secs` (defaults to 300s = 5 min, matching
/// Python's `_git` default).
pub async fn git_cmd(
    args: &[&str],
    cwd: Option<&Path>,
    timeout_secs: u64,
) -> (i32, String, String) {
    let mut cmd = match fleetify_core::git::tokio_command(cwd, args).await {
        Ok(cmd) => cmd,
        Err(e) => return (-1, String::new(), e.to_string()),
    };
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let output =
        tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), cmd.output()).await;
    match output {
        Err(_) => (-1, String::new(), "git command timed out".into()),
        Ok(Err(e)) => (-1, String::new(), e.to_string()),
        Ok(Ok(o)) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).trim().to_string(),
            String::from_utf8_lossy(&o.stderr).trim().to_string(),
        ),
    }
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

/// Clone `url` into `~/.fleetify/clones/<host>/<owner>/<repo>/` or fetch
/// if already present. Returns `(absolute_path, current_branch)`.
/// A remote URL as the user gave it, trimmed. One that starts with `-`
/// would reach git as an option rather than a repository, so it's refused
/// before git runs; every call also ends git's options with `--`.
fn remote_url(url: &str) -> Result<&str, CloneError> {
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

/// `git clone`'s arguments: options, then `--`, then the URL and the folder.
fn clone_args<'a>(url: &'a str, branch: Option<&'a str>, path: &'a str) -> Vec<&'a str> {
    let mut args = vec!["-c", "credential.helper=", "clone", "--filter=blob:none"];
    if let Some(b) = branch {
        args.push("--branch");
        args.push(b);
    }
    args.extend(["--", url, path]);
    args
}

/// The folder for the clone keyed `key` ([`clone_dir_key`]) under `root`,
/// with the folders above it created. Refused unless every part of `key` is
/// a plain folder name, and unless every folder on the way that already
/// exists is a real folder: a symlink there, one a cloned repo carries for
/// example, could point anywhere. The clone's own folder is left for git to
/// make; one that exists must be a real folder too.
fn prepare_clone_path(root: &Path, key: &str) -> Result<PathBuf, CloneError> {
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
enum Holds {
    /// Nothing: no folder, or an empty one. Clone into it.
    Vacant,
    /// The URL's clone. Fetch in it.
    Clone,
    /// Something else: another repo, or a folder that isn't a repo's top.
    Other,
}

/// What `path` holds for `url`: nothing, its clone (the top of a repo whose
/// `origin` is `url`, however spelled), or something else.
async fn folder_holds(path: &Path, url: &str) -> Holds {
    match std::fs::read_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Holds::Vacant,
        Ok(mut entries) => {
            if entries.next().is_none() {
                return Holds::Vacant;
            }
        }
        Err(_) => {}
    }
    let (rc, top, _) = git_cmd(&["rev-parse", "--show-toplevel"], Some(path), 30).await;
    let same_folder = rc == 0
        && fleetify_core::canonicalize_or_keep(Path::new(top.trim()))
            == fleetify_core::canonicalize_or_keep(path);
    if !same_folder {
        return Holds::Other;
    }
    let (rc, origin, _) = git_cmd(&["config", "--get", "remote.origin.url"], Some(path), 30).await;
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
async fn clone_dir_for(root: &Path, url: &str) -> Result<PathBuf, CloneError> {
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

pub async fn clone_or_pull(
    url: &str,
    branch: Option<&str>,
) -> Result<(String, String), CloneError> {
    let url = remote_url(url)?;
    let root = clones_root();
    // A folder already there is used only when it is this repo's clone.
    let path = clone_dir_for(&root, url).await?;

    if folder_holds(&path, url).await == Holds::Clone {
        // Best-effort fetch. A failed fetch (offline, auth changed)
        // still hands the path back — the user works with whatever
        // snapshot they already have. Matches Python behaviour.
        let (rc_f, _out, err) = git_cmd(&["fetch", "--all", "--prune"], Some(&path), 120).await;
        if rc_f != 0 {
            tracing::warn!(
                target: "clone",
                url = url,
                path = %path.to_string_lossy(),
                err = %err,
                "fetch failed (continuing with existing snapshot)"
            );
        }
    } else {
        let path_str = path.to_string_lossy().into_owned();
        // Authenticate private github.com clones with the Fleetify GitHub token
        // (no-op for public repos / non-github URLs). `-c credential.helper=`
        // disables Git Credential Manager so a non-interactive run fails fast
        // instead of blocking on a username prompt.
        let auth_url = inject_github_token(url);
        let args = clone_args(&auth_url, branch, &path_str);
        let (rc, _out, err) = git_cmd(&args, None, 300).await;
        if rc != 0 {
            // Best-effort cleanup so a partial clone doesn't block the next
            // attempt with the "not a git repository" branch above.
            if path.exists() {
                let _ = std::fs::remove_dir_all(&path);
            }
            // Redact the token if it leaked into the error text.
            let err = redact_token(&err);
            return Err(CloneError::Failed(if err.is_empty() {
                "git clone failed".into()
            } else {
                err
            }));
        }
    }

    let (rc_b, head_out, _) =
        git_cmd(&["rev-parse", "--abbrev-ref", "HEAD"], Some(&path), 30).await;
    let current_branch = if rc_b == 0 && !head_out.is_empty() {
        head_out
    } else {
        branch.unwrap_or("HEAD").to_string()
    };

    tracing::info!(
        target: "clone",
        url = url,
        path = %path.to_string_lossy(),
        branch = %current_branch,
        "clone ready"
    );
    Ok((path.to_string_lossy().into_owned(), current_branch))
}

/// Verify that `url` resolves to a reachable git remote — without actually
/// cloning. Runs `git ls-remote <url>` with a 20s timeout and
/// `GIT_TERMINAL_PROMPT=0` so a missing credential helper fails fast
/// instead of hanging the request. Auth (when present) still flows
/// through the system git credential helper, so private repos work
/// exactly like `git clone` does.
pub async fn check_accessible(url: &str) -> Result<(), CloneError> {
    let url = remote_url(url)?;
    let mut cmd = fleetify_core::git::tokio_command(None, &["ls-remote", "--", url])
        .await
        .map_err(|e| CloneError::Failed(e.to_string()))?;
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let output = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await;
    match output {
        Err(_) => Err(CloneError::Failed("git ls-remote timed out".into())),
        Ok(Err(e)) => Err(CloneError::Failed(format!("git launch failed: {e}"))),
        Ok(Ok(o)) => {
            if o.status.success() {
                Ok(())
            } else {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                Err(CloneError::Failed(if err.is_empty() {
                    format!("git ls-remote exited {}", o.status.code().unwrap_or(-1))
                } else {
                    err
                }))
            }
        }
    }
}

/// Remote branch inventory for a URL — read via `ls-remote` so the composer
/// can offer real branches BEFORE the deferred clone runs.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct RemoteBranches {
    /// The remote's HEAD target (its default branch), when advertised.
    pub default_branch: Option<String>,
    /// All `refs/heads/*` names, remote order preserved.
    pub branches: Vec<String>,
}

/// Parse `git ls-remote --symref <url> HEAD refs/heads/*` output.
/// Lines look like:
///   `ref: refs/heads/main\tHEAD`      (the symref → default branch)
///   `<sha>\tHEAD`
///   `<sha>\trefs/heads/main`
fn parse_ls_remote(out: &str) -> RemoteBranches {
    let mut default_branch = None;
    let mut branches = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("ref: ") {
            if let Some(target) = rest.split_whitespace().next() {
                if let Some(name) = target.strip_prefix("refs/heads/") {
                    default_branch = Some(name.to_string());
                }
            }
            continue;
        }
        if let Some(refname) = line.split_whitespace().nth(1) {
            if let Some(name) = refname.strip_prefix("refs/heads/") {
                if !branches.iter().any(|b| b == name) {
                    branches.push(name.to_string());
                }
            }
        }
    }
    RemoteBranches {
        default_branch,
        branches,
    }
}

/// List a remote's branches + default without cloning. Same auth path as the
/// clone itself (GitHub token injection for private repos, credential helper
/// disabled so a missing credential fails fast instead of prompting).
pub async fn list_remote_branches(url: &str) -> Result<RemoteBranches, CloneError> {
    let url = remote_url(url)?;
    let auth_url = inject_github_token(url);
    let mut cmd = fleetify_core::git::tokio_command(
        None,
        &[
            "-c",
            "credential.helper=",
            "ls-remote",
            "--symref",
            "--",
            &auth_url,
            "HEAD",
            "refs/heads/*",
        ],
    )
    .await
    .map_err(|e| CloneError::Failed(e.to_string()))?;
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let output = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await;
    match output {
        Err(_) => Err(CloneError::Failed("git ls-remote timed out".into())),
        Ok(Err(e)) => Err(CloneError::Failed(format!("git launch failed: {e}"))),
        Ok(Ok(o)) => {
            if o.status.success() {
                Ok(parse_ls_remote(&String::from_utf8_lossy(&o.stdout)))
            } else {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                Err(CloneError::Failed(redact_token(&if err.is_empty() {
                    format!("git ls-remote exited {}", o.status.code().unwrap_or(-1))
                } else {
                    err
                })))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A managed clone is a folder agents work in: fetching and pulling it
    /// runs none of the commands its git config names.
    #[tokio::test]
    async fn fetch_and_pull_run_no_command_the_clones_git_config_names() {
        let tmp = tempfile::tempdir().unwrap();
        let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
        for args in [
            &["fetch", "origin"][..],
            &["pull", "--ff-only", "origin", "main"],
        ] {
            let (rc, _, err) = git_cmd(args, Some(&trap.repo), 30).await;
            assert_eq!(rc, 0, "git {args:?}: {err}");
            trap.assert_untouched(&format!("git {args:?}"));
        }
    }

    #[test]
    fn parse_ls_remote_extracts_default_and_heads() {
        let out = "ref: refs/heads/main\tHEAD\n\
                   aaaa\tHEAD\n\
                   aaaa\trefs/heads/main\n\
                   bbbb\trefs/heads/develop\n\
                   cccc\trefs/heads/feature/x\n";
        let parsed = parse_ls_remote(out);
        assert_eq!(parsed.default_branch.as_deref(), Some("main"));
        assert_eq!(parsed.branches, vec!["main", "develop", "feature/x"]);
    }

    #[test]
    fn parse_ls_remote_tolerates_missing_symref_and_dupes() {
        let out = "aaaa\trefs/heads/main\naaaa\trefs/heads/main\nbbbb\tHEAD\n";
        let parsed = parse_ls_remote(out);
        assert_eq!(parsed.default_branch, None);
        assert_eq!(parsed.branches, vec!["main"]);
        assert_eq!(
            parse_ls_remote(""),
            RemoteBranches {
                default_branch: None,
                branches: vec![]
            }
        );
    }

    #[test]
    fn repo_name_from_url_handles_https_ssh_and_no_dotgit() {
        assert_eq!(
            repo_name_from_url("https://github.com/anthropics/anthropic-sdk-python.git"),
            "anthropic-sdk-python"
        );
        assert_eq!(
            repo_name_from_url("git@github.com:user/My.Cool-Repo.git"),
            "My.Cool-Repo"
        );
        assert_eq!(
            repo_name_from_url("https://gitlab.com/group/sub/proj"),
            "proj"
        );
        // Edge: trailing slash + no .git.
        assert_eq!(repo_name_from_url("https://github.com/o/r/"), "r");
        // Edge: bare host as last segment — Python returns the host
        // verbatim because dots are safe. The function isn't trying
        // to detect "real" repos, just produce a sensible folder
        // name from what the user pasted.
        assert_eq!(repo_name_from_url("https://example.com/"), "example.com");
    }

    #[test]
    fn repo_name_from_url_falls_back_to_repo_when_segment_is_pure_garbage() {
        // Last "segment" is empty / all-unsafe chars → fallback "repo".
        assert_eq!(repo_name_from_url("/"), "repo");
        assert_eq!(repo_name_from_url(":"), "repo");
        assert_eq!(repo_name_from_url("---"), "repo");
    }

    #[test]
    fn repo_name_from_url_strips_unsafe_chars() {
        assert_eq!(
            repo_name_from_url("https://example.com/weird name!"),
            "weird-name"
        );
    }

    #[test]
    fn clone_dir_key_disambiguates_same_leaf_across_owners() {
        // The whole point: two different repos that share a leaf name must
        // NOT collide into one clone dir.
        let a = clone_dir_key("https://github.com/team-a/api.git");
        let b = clone_dir_key("https://github.com/team-b/api.git");
        assert_ne!(a, b);
        assert_eq!(a, "github.com/team-a/api");
        assert_eq!(b, "github.com/team-b/api");
    }

    #[test]
    fn clone_dir_key_handles_https_ssh_scp_and_no_dotgit() {
        assert_eq!(
            clone_dir_key("https://github.com/anthropics/sdk.git"),
            "github.com/anthropics/sdk"
        );
        assert_eq!(
            clone_dir_key("git@github.com:user/My.Repo.git"),
            "github.com/user/My.Repo"
        );
        assert_eq!(
            clone_dir_key("https://gitlab.com/group/sub/proj"),
            "gitlab.com/group/sub/proj"
        );
        // Trailing slash, no .git.
        assert_eq!(clone_dir_key("https://github.com/o/r/"), "github.com/o/r");
    }

    #[test]
    fn clone_dir_key_falls_back_to_leaf_when_unparseable() {
        // No host/owner discernible → fall back to the safe leaf name so we
        // never produce an empty or path-traversing key.
        assert_eq!(clone_dir_key("weird-name"), "weird-name");
        assert_eq!(clone_dir_key("/"), "repo");
    }

    /// Every folder of a key is a plain name: no `.` or `..`, and none that
    /// starts with a dot, whatever the URL says.
    fn assert_plain_key(url: &str) {
        let key = clone_dir_key(url);
        assert!(!key.is_empty(), "{url}: empty key");
        for part in Path::new(&key).components() {
            match part {
                std::path::Component::Normal(name) => {
                    let name = name.to_string_lossy();
                    assert!(
                        !name.starts_with('.'),
                        "{url}: key {key:?} has the dot-leading folder {name:?}"
                    );
                }
                other => panic!("{url}: key {key:?} has the part {other:?}"),
            }
        }
    }

    #[test]
    fn clone_dir_key_never_climbs_out_of_the_clones_root() {
        for url in [
            "https://example.com/../../../.vim/pack/x/start/x",
            "https://github.com/o/../../x",
            "https://github.com/o/./r",
            "https://../x/y",
            "https://./x/y",
            "ssh://git@host/../../.ssh/x",
            "git@host:../../x",
            "git@..:x/y",
            "..",
            ".",
            "../..",
            "https://github.com/o/r/.git/hooks",
        ] {
            assert_plain_key(url);
        }
        assert_eq!(
            clone_dir_key("https://example.com/../../../.vim/pack/x/start/x"),
            "example.com/vim/pack/x/start/x"
        );
        assert_eq!(clone_dir_key(".."), "repo");
        assert_eq!(repo_name_from_url(".."), "repo");
    }

    #[test]
    fn clone_dir_key_keeps_a_dot_leading_repo_as_its_own_folder() {
        // `org/.github` is a real repo name. It keeps a folder of its own
        // rather than becoming the org folder that holds its other clones.
        assert_eq!(
            clone_dir_key("https://github.com/org/.github"),
            "github.com/org/github"
        );
        assert_eq!(
            repo_name_from_url("https://github.com/org/.github"),
            "github"
        );
    }

    #[test]
    fn clone_path_refuses_a_key_that_is_not_plain_folder_names() {
        let root = tempfile::tempdir().unwrap();
        for key in ["../x", "a/../../x", "/abs", "", "a/./b"] {
            assert!(
                prepare_clone_path(root.path(), key).is_err(),
                "{key:?} must be refused"
            );
        }
        let ok = prepare_clone_path(root.path(), "github.com/o/r").unwrap();
        assert_eq!(ok, root.path().join("github.com/o/r"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(root.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "the clones root is the user's alone");
        }
        // The folders above the clone exist; the clone's own is git's to make.
        assert!(root.path().join("github.com/o").is_dir());
        assert!(!ok.exists());
    }

    /// A folder on the way to a clone that is a symlink, for example one a
    /// cloned repo carries, could point anywhere: the clone is refused.
    #[cfg(unix)]
    #[test]
    fn clone_path_refuses_a_symlink_on_the_way() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("github.com/o/r")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), root.path().join("github.com/o/r/link"))
            .unwrap();
        let err = prepare_clone_path(root.path(), "github.com/o/r/link/x").unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert!(std::fs::read_dir(elsewhere.path())
            .unwrap()
            .next()
            .is_none());

        std::os::unix::fs::symlink(elsewhere.path(), root.path().join("gitlab.com")).unwrap();
        assert!(prepare_clone_path(root.path(), "gitlab.com/o/r").is_err());
    }

    #[test]
    fn remote_url_refuses_what_git_would_read_as_an_option() {
        for url in ["-uhelp", "--upload-pack=touch marker", "  -x  "] {
            let err = remote_url(url).expect_err(url);
            assert!(
                err.to_string().contains("can't start with '-'"),
                "{url}: {err}"
            );
        }
        assert!(remote_url("").is_err());
        assert!(remote_url("   ").is_err());
        assert_eq!(
            remote_url("  https://github.com/a/b  ").unwrap(),
            "https://github.com/a/b"
        );
        assert_eq!(
            remote_url("git@github.com:a/b.git").unwrap(),
            "git@github.com:a/b.git"
        );
    }

    #[test]
    fn clone_args_end_options_before_the_url() {
        let args = clone_args("https://github.com/a/b", Some("main"), "/tmp/b");
        let sep = args
            .iter()
            .position(|a| *a == "--")
            .expect("a -- separator");
        assert_eq!(&args[sep + 1..], ["https://github.com/a/b", "/tmp/b"]);
        assert!(
            args[..sep].contains(&"--branch"),
            "options stay before --: {args:?}"
        );
        let plain = clone_args("https://github.com/a/b", None, "/tmp/b");
        assert_eq!(
            &plain[plain.len() - 3..],
            ["--", "https://github.com/a/b", "/tmp/b"]
        );
    }

    #[tokio::test]
    async fn option_shaped_urls_never_reach_git() {
        for url in ["-uhelp", "--upload-pack=touch marker"] {
            let msg = |e: CloneError| e.to_string();
            assert!(msg(check_accessible(url).await.unwrap_err()).contains("can't start with '-'"));
            assert!(
                msg(list_remote_branches(url).await.unwrap_err()).contains("can't start with '-'")
            );
            assert!(
                msg(clone_or_pull(url, None).await.unwrap_err()).contains("can't start with '-'")
            );
        }
    }

    fn git_available() -> bool {
        fleetify_core::process::command("git")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// A git repo at `path` whose `origin` is `url`, as a clone leaves it.
    fn repo_with_origin(path: &Path, url: &str) {
        std::fs::create_dir_all(path).unwrap();
        for args in [vec!["init", "-q"], vec!["remote", "add", "origin", url]] {
            let ok = fleetify_core::process::command("git")
                .args(&args)
                .current_dir(path)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
    }

    /// A folder already there is reused for its own repo: same origin, the
    /// same repo however the URL is spelled, a stored token included.
    #[tokio::test]
    async fn a_clone_folder_is_reused_for_its_own_repo() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("github.com/org/repo");
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/repo")
                .await
                .unwrap(),
            folder,
            "nothing there yet: the plain folder"
        );
        repo_with_origin(
            &folder,
            "https://x-access-token:abc@github.com/org/repo.git",
        );
        for url in [
            "https://github.com/org/repo",
            "https://github.com/org/repo.git",
            "https://github.com/org/repo/",
            "https://GitHub.com/org/repo",
        ] {
            assert_eq!(
                clone_dir_for(root.path(), url).await.unwrap(),
                folder,
                "{url}"
            );
        }
    }

    /// Two repos whose URLs map to the same folder, `org/.github` and
    /// `org/github` for one, don't share it: the second gets a folder of its
    /// own, named after a hash of its URL, and keeps it.
    #[tokio::test]
    async fn another_repo_with_the_same_folder_name_gets_a_folder_of_its_own() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let taken = root.path().join("github.com/org/github");
        repo_with_origin(&taken, "https://github.com/org/github");

        let own = clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .unwrap();

        assert_ne!(own, taken);
        assert_eq!(own.parent(), taken.parent());
        let name = own.file_name().unwrap().to_string_lossy().into_owned();
        let hash = name
            .strip_prefix("github-")
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "{name}"
        );
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/.github")
                .await
                .unwrap(),
            own,
            "the same folder every time"
        );
        repo_with_origin(&own, "https://github.com/org/.github");
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/.github")
                .await
                .unwrap(),
            own,
            "reused once the clone is there"
        );
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/github")
                .await
                .unwrap(),
            taken
        );
    }

    /// A folder that isn't the top of a repo of its own, one inside another
    /// repo for example, isn't reused.
    #[tokio::test]
    async fn a_folder_inside_another_repo_is_not_reused() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        repo_with_origin(&root.path().join("github.com/o"), "https://github.com/o/r");
        let inner = root.path().join("github.com/o/r");
        std::fs::create_dir_all(inner.join("src")).unwrap();

        let dir = clone_dir_for(root.path(), "https://github.com/o/r")
            .await
            .unwrap();

        assert_ne!(dir, inner);
    }

    /// When the hashed folder is taken by another repo too, the clone is
    /// refused rather than reusing someone else's folder.
    #[tokio::test]
    async fn a_clone_is_refused_when_both_folders_are_taken() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        repo_with_origin(
            &root.path().join("github.com/org/github"),
            "https://github.com/org/github",
        );
        let own = clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .unwrap();
        repo_with_origin(&own, "https://example.com/somebody/else");

        assert!(clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn check_accessible_rejects_empty_url() {
        let result = check_accessible("").await;
        assert!(result.is_err(), "expected empty URL to be rejected");
    }

    #[tokio::test]
    async fn check_accessible_rejects_whitespace_only_url() {
        let result = check_accessible("   ").await;
        assert!(
            result.is_err(),
            "expected whitespace-only URL to be rejected"
        );
    }
}
