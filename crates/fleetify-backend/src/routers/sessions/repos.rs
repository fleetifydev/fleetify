//! GitHub repositories: listing, cloning, branches, access checks.

use super::*;

pub(super) async fn list_user_repos(AuthUser(_u): AuthUser) -> Result<Json<Value>, ApiError> {
    // Lists every repo the gh-authed user can reach — owned, collaborator,
    // AND organization-member — via `gh api /user/repos` with an explicit
    // `affiliation` filter. `gh repo list` (no owner) only returns *owned*
    // repos and silently drops org repos, so we use the REST endpoint and map
    // its raw fields into the renderer's `GhRepo` shape. Inherits whatever
    // auth state the user configured (web login, token, SSH).
    let gh = match which::which("gh") {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => {
            return Err(ApiError::Internal(
                "gh CLI is not installed — install it from cli.github.com to list repos".into(),
            ));
        }
    };
    let proc = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        fleetify_core::process::tokio_command(&gh)
            .args([
                "api",
                "user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100",
            ])
            .output(),
    )
    .await
    .map_err(|_| ApiError::Internal("gh api user/repos timed out".into()))?
    .map_err(|e| ApiError::Internal(format!("spawn gh failed: {e}")))?;
    if !proc.status.success() {
        let stderr = String::from_utf8_lossy(&proc.stderr).trim().to_string();
        let msg = if stderr.is_empty() {
            "gh api user/repos failed".to_string()
        } else {
            stderr
        };
        let low = msg.to_lowercase();
        if low.contains("authentication")
            || low.contains("logged in")
            || low.contains("gh auth login")
            || low.contains("bad credentials")
            || low.contains("http 401")
        {
            return Err(ApiError::Forbidden(
                "Not signed in to gh — run `gh auth login` in your terminal".into(),
            ));
        }
        return Err(ApiError::BadRequest(msg));
    }
    let raw: Vec<Value> = serde_json::from_slice(&proc.stdout).unwrap_or_default();
    Ok(Json(Value::Array(rest_repos_to_gh_shape(&raw))))
}

/// Map a raw GitHub REST `/user/repos` array into the renderer's `GhRepo`
/// shape (`nameWithOwner`/`description`/`url`/`sshUrl`/`isPrivate`/
/// `updatedAt`), dedupe by `nameWithOwner`, and sort newest-first. Kept in
/// sync with the Tauri shell's `map_gh_repo` + `parse_gh_api_repos`
/// (crates/fleetify-desktop/src/github_link.rs), which feed the same shape to the
/// renderer's `GhRepo` type.
pub(super) fn rest_repos_to_gh_shape(raw: &[Value]) -> Vec<Value> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out: Vec<Value> = Vec::new();
    for r in raw {
        let name = r.get("full_name").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() || !seen.insert(name.to_string()) {
            continue;
        }
        out.push(json!({
            "nameWithOwner": name,
            "description":   r.get("description").cloned().unwrap_or(Value::Null),
            "url":           r.get("html_url").and_then(|v| v.as_str()).unwrap_or(""),
            "sshUrl":        r.get("ssh_url").and_then(|v| v.as_str()).unwrap_or(""),
            "isPrivate":     r.get("private").and_then(|v| v.as_bool()).unwrap_or(false),
            "updatedAt":     r.get("updated_at").and_then(|v| v.as_str()).unwrap_or(""),
        }));
    }
    out.sort_by(|a, b| {
        let av = a.get("updatedAt").and_then(|x| x.as_str()).unwrap_or("");
        let bv = b.get("updatedAt").and_then(|x| x.as_str()).unwrap_or("");
        bv.cmp(av)
    });
    out
}

#[derive(Deserialize)]
pub(super) struct CloneBody {
    url: String,
    #[serde(default)]
    branch: Option<String>,
}

pub(super) async fn clone_repository(
    AuthUser(_u): AuthUser,
    Json(b): Json<CloneBody>,
) -> Result<Json<Value>, ApiError> {
    let result = crate::services::git::clone::clone_or_pull(&b.url, b.branch.as_deref()).await;
    match result {
        Ok((path, branch)) => Ok(Json(json!({
            "path": path,
            "branch": branch,
        }))),
        Err(crate::services::git::clone::CloneError::Failed(msg)) => Err(ApiError::BadRequest(msg)),
    }
}

/// Remote branch inventory for a URL — lets the composer's branch chip work
/// in Git mode BEFORE the deferred clone runs (`ls-remote`, no disk writes).
pub(super) async fn list_remote_branches(
    AuthUser(_u): AuthUser,
    Json(b): Json<CloneBody>,
) -> Result<Json<Value>, ApiError> {
    match crate::services::git::clone::list_remote_branches(&b.url).await {
        Ok(r) => Ok(Json(json!({
            "default_branch": r.default_branch,
            "branches": r.branches,
        }))),
        Err(crate::services::git::clone::CloneError::Failed(msg)) => Err(ApiError::BadRequest(msg)),
    }
}

#[derive(Deserialize)]
pub(super) struct CheckBody {
    url: String,
}

pub(super) async fn check_repo_accessible(
    AuthUser(_u): AuthUser,
    Json(b): Json<CheckBody>,
) -> Result<Json<Value>, ApiError> {
    match crate::services::git::clone::check_accessible(&b.url).await {
        Ok(()) => Ok(Json(json!({ "ok": true }))),
        Err(crate::services::git::clone::CloneError::Failed(msg)) => Err(ApiError::BadRequest(msg)),
    }
}
