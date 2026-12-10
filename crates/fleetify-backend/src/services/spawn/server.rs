//! A spawn that names a saved server: which server it means, the mode it
//! runs in there, and its folder, on the server for run and here for
//! attach. Never the wrong machine: a server that doesn't match gaps, and a
//! run folder is never looked up among this machine's folders.

use super::hints::{match_known, norm, ProjectResolution};
use super::resolve::{known_project_paths, known_server_folders, local_project, resolve};
use super::types::{Gap, GapReason, RawSpawn, ResolvedSpawn};
use crate::app_state::AppState;
use crate::services::remote::model::{Policy, RemoteConnection};
use crate::services::remote::probe::{Platform, ProbeResult};
use crate::services::remote::win::paths::{is_drive_path, join as win_join};
use crate::services::remote::{policy, store, summary};

/// The saved server a spawn's hint names.
#[derive(Debug)]
pub enum ServerMatch {
    /// Boxed: a connection is large, and the other arms carry little.
    One(Box<RemoteConnection>),
    /// Several match equally well: their names, sorted.
    Many(Vec<String>),
    None,
}

/// Match `hint` against the user's `connections`, taking the first rule
/// that matches anything: an exact id; a name equal ignoring ASCII case;
/// equal names once normalized (letters and digits only, lowercase); names
/// where either normalized form contains the other. One hit → `One`;
/// several at one rule → `Many`.
pub fn match_server(hint: &str, connections: &[RemoteConnection]) -> ServerMatch {
    let hint = hint.trim();
    if hint.is_empty() {
        return ServerMatch::None;
    }
    if let Some(c) = connections.iter().find(|c| c.id == hint) {
        return ServerMatch::One(Box::new(c.clone()));
    }
    let n = norm(hint);
    let rules: [&dyn Fn(&RemoteConnection) -> bool; 3] = [
        &|c| c.name.eq_ignore_ascii_case(hint),
        &|c| !n.is_empty() && norm(&c.name) == n,
        &|c| {
            let m = norm(&c.name);
            !n.is_empty() && !m.is_empty() && (m.contains(&n) || n.contains(&m))
        },
    ];
    for rule in rules {
        let hits: Vec<&RemoteConnection> = connections.iter().filter(|c| rule(c)).collect();
        match hits.as_slice() {
            [] => continue,
            [one] => return ServerMatch::One(Box::new((*one).clone())),
            many => {
                let mut names: Vec<String> = many.iter().map(|c| c.name.clone()).collect();
                names.sort_unstable();
                return ServerMatch::Many(names);
            }
        }
    }
    ServerMatch::None
}

/// The mode a spawn on `connection` that names none takes: the server's
/// default, on any server and from any machine.
pub(super) fn default_mode(connection: &RemoteConnection) -> &'static str {
    connection.default_mode.as_str()
}

/// `path` as an absolute folder on the server: an absolute path is itself
/// (a drive path only on a server whose last probe found Windows), and `~`
/// or `~/rest` is under the home the server's last probe found, joined with
/// a backslash under a Windows home. Anything else, or a `~` with no known
/// home, gives none.
pub(super) fn expand_home(path: &str, probe: Option<&ProbeResult>) -> Option<String> {
    let path = path.trim();
    let windows = probe.is_some_and(|p| p.platform == Platform::Windows);
    if path.starts_with('/') || (windows && is_drive_path(path)) {
        return Some(path.to_string());
    }
    let home = probe
        .map(|p| p.home.trim().trim_end_matches('/'))
        .filter(|h| !h.is_empty())?;
    if path == "~" {
        return Some(home.to_string());
    }
    if is_drive_path(home) {
        let rest = path
            .strip_prefix("~/")
            .or_else(|| path.strip_prefix("~\\"))?;
        return Some(win_join(home, rest));
    }
    path.strip_prefix("~/").map(|rest| format!("{home}/{rest}"))
}

/// Resolve a spawn request as `resolve` does, and when it names a server,
/// match the server among `user_id`'s saved ones, settle the mode, and
/// resolve the folder: on the server for run, here for attach. Gaps:
/// - the server doesn't match one: `server`, `Ambiguous`, with the
///   candidates (every saved name when none matched, none when none are
///   saved);
/// - run without a usable folder: `project_path`.
pub async fn resolve_for(st: &AppState, user_id: Option<&str>, raw: &RawSpawn) -> ResolvedSpawn {
    let pool = &st.auth.pool;
    let known = known_project_paths(pool, user_id).await;
    let mut r = resolve(raw, &known);
    let Some(hint) = r.spec.server.clone() else {
        return r;
    };

    let connections = match store::list(pool, user_id).await {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(error = %e, "spawn: reading the saved servers failed");
            Vec::new()
        }
    };
    let connection = match match_server(&hint, &connections) {
        ServerMatch::One(c) => c,
        ServerMatch::Many(names) => {
            r.spec.server = None;
            r.gaps.push(server_gap(names));
            return r;
        }
        ServerMatch::None => {
            r.spec.server = None;
            r.gaps.push(server_gap(
                connections.iter().map(|c| c.name.clone()).collect(),
            ));
            return r;
        }
    };
    r.spec.server = Some(connection.id.clone());
    let probe = st.remote.last_probe(&connection.id).await;
    let mode = r
        .spec
        .mode
        .clone()
        .unwrap_or_else(|| default_mode(&connection).to_string());

    let folder_hint = r.spec.project_path.take();
    if mode == "run" {
        r.spec.project_path = match folder_hint.as_deref().filter(|h| !h.trim().is_empty()) {
            None => {
                r.gaps.push(project_gap(GapReason::Missing, vec![]));
                None
            }
            Some(h) => match expand_home(h, probe.as_ref()) {
                Some(path) => Some(path),
                None => {
                    let folders = known_server_folders(pool, user_id, &connection.id).await;
                    match match_known(h, &folders) {
                        ProjectResolution::One(p) => Some(p),
                        ProjectResolution::Many(ps) => {
                            r.gaps.push(project_gap(GapReason::Ambiguous, ps));
                            None
                        }
                        ProjectResolution::None => {
                            r.gaps.push(project_gap(GapReason::Missing, vec![]));
                            None
                        }
                    }
                }
            },
        };
    } else {
        r.spec.project_path = local_project(folder_hint.as_deref(), &known, &mut r.gaps);
    }
    r.spec.mode = Some(mode);
    r
}

/// The agent a spawn on server `connection` gets when it names none: the
/// first one installed and signed in there that can run there and that
/// the server's policy allows (a read-only server runs only the agents
/// known to stay read only); the turn's own check says what's missing
/// otherwise.
pub async fn server_tool(st: &AppState, connection: &RemoteConnection) -> String {
    let read_only = connection.policy == Policy::ReadOnly;
    summary::ready_agents(st.remote.last_probe(&connection.id).await.as_ref())
        .into_iter()
        .find(|id| !read_only || policy::stays_read_only(id))
        .map(|id| id.to_string())
        .unwrap_or_else(|| crate::intelligence::DEFAULT_TOOL.to_string())
}

/// What a spawn naming a server that matches none of the saved `names`
/// is told.
pub(super) fn unknown_server(hint: &str, names: &[String]) -> String {
    if names.is_empty() {
        format!("No saved server is called \"{hint}\". Add it in Settings → Remote first.")
    } else {
        format!(
            "No saved server is called \"{hint}\". Your servers: {}.",
            names.join(", ")
        )
    }
}

/// What a spawn naming a server that matches several saved `names` is told.
pub(super) fn ambiguous_server(hint: &str, names: &[String]) -> String {
    format!(
        "\"{hint}\" could be {}. Name one of them.",
        names.join(", ")
    )
}

fn server_gap(candidates: Vec<String>) -> Gap {
    Gap {
        field: "server".into(),
        reason: GapReason::Ambiguous,
        candidates,
    }
}

fn project_gap(reason: GapReason, candidates: Vec<String>) -> Gap {
    Gap {
        field: "project_path".into(),
        reason,
        candidates,
    }
}
