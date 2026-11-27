//! The Claude Code adapter: which Claude Code sessions are open outside
//! Fleetify, under every Claude account, and where each one's transcript is.
//!
//! Claude Code lists its live sessions with `claude agents --json` (checked
//! against 2.1.332): a JSON array with one entry per session. An interactive
//! entry carries `pid` and `status`; a background entry carries `id` (its
//! short id) and `state`.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sqlx::SqlitePool;

use super::{AccountListing, ExternalState, ExternalWhere, LiveSession};
use crate::models::account::SYSTEM_ACCOUNT_ID;
use crate::services::{accounts, claude_history};

/// The provider, as in `sessions.tool`.
const TOOL: &str = "claude-code";

/// The variable that points Claude Code at an account's config dir.
const CONFIG_DIR_ENV: &str = "CLAUDE_CONFIG_DIR";

/// How long one account's listing may take before it counts as unknown.
const LIST_TIMEOUT: Duration = Duration::from_secs(8);

/// A first prompt longer than this is cut when it becomes a title.
const TITLE_PROMPT_CHARS: usize = 60;

/// What a session is doing, from the `status` (interactive) or `state`
/// (background) of its entry. `waiting_for` says the entry names something
/// it waits on.
pub fn map_state(status: Option<&str>, state: Option<&str>, waiting_for: bool) -> ExternalState {
    if waiting_for || status == Some("waiting") || state == Some("waiting") {
        return ExternalState::NeedsYou;
    }
    match status.or(state) {
        // `blocked` is what a background session at rest reports. Spec §9
        // still has to settle whether it can also mean it needs the user.
        Some("blocked" | "idle" | "done" | "stopped" | "completed" | "failed" | "error") => {
            ExternalState::Idle
        }
        // Anything else is at work, and so is an entry with neither field.
        _ => ExternalState::Working,
    }
}

/// The sessions in the output of `claude agents --json`. `None` when the
/// output isn't a JSON array, which leaves what is open unknown.
///
/// `origins` maps a background session to the conversation it forked from,
/// and `spares` names the pool workers that are no conversation at all; both
/// come from the account's roster. An entry is read field by field, so a
/// field of an unexpected type costs that field, never the whole listing.
pub fn parse_agents_json(
    bytes: &[u8],
    account_id: Option<&str>,
    origins: &HashMap<String, String>,
    spares: &HashSet<String>,
) -> Option<Vec<LiveSession>> {
    let entries: Vec<Value> = serde_json::from_slice(bytes).ok()?;
    let sessions = entries
        .iter()
        .filter_map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            };
            let where_ = match text("kind")? {
                "interactive" => ExternalWhere::Terminal,
                "background" => ExternalWhere::Background,
                _ => return None,
            };
            let session_id = text("sessionId")?;
            let cwd = text("cwd")?;
            if spares.contains(session_id) {
                return None;
            }
            // A background session is a fresh fork; the conversation the
            // user knows is the one it forked from.
            let upstream_id = match where_ {
                ExternalWhere::Background => origins
                    .get(session_id)
                    .map(String::as_str)
                    .unwrap_or(session_id),
                ExternalWhere::Terminal => session_id,
            };
            let waiting_for = entry.get("waitingFor").is_some_and(|v| !v.is_null());
            Some(LiveSession {
                tool: TOOL,
                upstream_id: upstream_id.to_string(),
                cwd: cwd.to_string(),
                where_,
                state: map_state(text("status"), text("state"), waiting_for),
                pid: entry.get("pid").and_then(Value::as_i64),
                short_id: text("id").map(str::to_string),
                name: text("name")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                account_id: account_id.map(str::to_string),
                transcript: None,
            })
        })
        .collect();
    Some(sessions)
}

/// Extract a 36-char UUID from a transcript path's basename (`<uuid>.jsonl`),
/// or accept a bare UUID. Returns None for anything not UUID-shaped.
fn origin_id_from_path(s: &str) -> Option<String> {
    let stem = Path::new(s)
        .file_stem()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| s.to_string());
    let ok = stem.len() == 36
        && stem.as_bytes().iter().enumerate().all(|(i, b)| {
            if i == 8 || i == 13 || i == 18 || i == 23 {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    ok.then_some(stem)
}

/// The `workers` of Claude's supervisor roster, `<config dir>/daemon/roster.json`.
/// `None` when the roster is missing or unreadable.
fn roster_workers(config_dir: &Path) -> Option<serde_json::Map<String, Value>> {
    let bytes = std::fs::read(config_dir.join("daemon").join("roster.json")).ok()?;
    let mut roster: Value = serde_json::from_slice(&bytes).ok()?;
    match roster.get_mut("workers")?.take() {
        Value::Object(workers) => Some(workers),
        _ => None,
    }
}

/// Map each live background session id → the ORIGINAL conversation it forked
/// from, read from Claude's supervisor roster under the account's config dir.
///
/// `/background` mints a *fresh* background session id whose transcript starts
/// empty, but records the conversation it detached from under
/// `workers.<id>.dispatch.launch.sessionId` (a path to the original `.jsonl`).
/// That's the only reliable link back — `claude agents --json` doesn't expose
/// it. Surfacing the ORIGIN id (not the throwaway fork id) is what makes the
/// Fleet row load the real prior conversation and resume it where the user left
/// off, and collapses repeated `/bg` of one conversation into a single row.
/// Missing/unreadable roster → empty map (callers fall back to the fork id).
pub(crate) fn origin_conversation_map(config_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(workers) = roster_workers(config_dir) else {
        return map;
    };
    for worker in workers.values() {
        let sid = worker.get("sessionId").and_then(|v| v.as_str());
        let launch = worker.get("dispatch").and_then(|d| d.get("launch"));
        let mode = launch.and_then(|l| l.get("mode")).and_then(|v| v.as_str());
        let src = launch
            .and_then(|l| l.get("sessionId"))
            .and_then(|v| v.as_str());
        if let (Some(sid), Some("resume"), Some(src)) = (sid, mode, src) {
            if let Some(orig) = origin_id_from_path(src) {
                if orig != sid {
                    map.insert(sid.to_string(), orig);
                }
            }
        }
    }
    map
}

/// Session ids of daemon SPARE workers — pre-warmed `claude --bg-spare`
/// processes Claude keeps in a pool to instantly claim the next `/bg`. They
/// appear in `claude agents --json` as `kind:"background"` but are NOT real
/// conversations (roster `dispatch.source == "spare"`, name is just their own
/// id). Without excluding them the poller surfaces phantom rows that look like
/// they spawned themselves.
pub(crate) fn spare_session_ids(config_dir: &Path) -> HashSet<String> {
    let mut set = HashSet::new();
    let Some(workers) = roster_workers(config_dir) else {
        return set;
    };
    for worker in workers.values() {
        let source = worker
            .get("dispatch")
            .and_then(|d| d.get("source"))
            .and_then(|v| v.as_str());
        if source == Some("spare") {
            if let Some(sid) = worker.get("sessionId").and_then(|v| v.as_str()) {
                set.insert(sid.to_string());
            }
        }
    }
    set
}

/// Every Claude account as `(account_id, config_dir, env)`: the id as in
/// `sessions.account_id`, the folder its transcripts and roster are in, and
/// what to add to the environment so `claude` runs under it.
///
/// Claude accounts are config dirs, not home folders. Each entry's `env` is
/// what [`accounts::resolve_env`] returns for its id, so a turn Fleetify runs
/// for a row made from a listing resumes where that listing found it.
///
/// 1. System, the login in `~/.claude`. Its id is explicit, because a row
///    without an account follows the user's main account, which may be
///    another one.
/// 2. The `~/.claude-<name>` dirs the user made with `CLAUDE_CONFIG_DIR`.
/// 3. The accounts added in Fleetify.
pub async fn claude_accounts(
    pool: &SqlitePool,
) -> Vec<(Option<String>, PathBuf, Vec<(String, String)>)> {
    let env_for = |dir: &Path| {
        vec![(
            CONFIG_DIR_ENV.to_string(),
            dir.to_string_lossy().into_owned(),
        )]
    };

    let mut found = vec![(
        Some(SYSTEM_ACCOUNT_ID.to_string()),
        fleetify_core::user_home().join(".claude"),
        Vec::new(),
    )];
    for (name, dir, _) in accounts::discovered_config_dirs(TOOL) {
        let env = env_for(&dir);
        found.push((
            Some(format!("{}{name}", accounts::DISCOVERED_PREFIX)),
            dir,
            env,
        ));
    }
    let managed: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, home_dir FROM accounts \
         WHERE provider_id IN ('claude','claude-code') AND home_dir IS NOT NULL \
         ORDER BY created_at, id",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::debug!("could not read the Claude accounts: {e}");
        Vec::new()
    });
    for (id, home_dir) in managed {
        let dir = PathBuf::from(home_dir);
        let env = env_for(&dir);
        found.push((Some(id), dir, env));
    }
    found
}

/// What is open outside Fleetify under every Claude account: one listing per
/// account of [`claude_accounts`], in its order.
///
/// A session shows up once it has a transcript; a fresh `claude` without a
/// message has nothing to show. A listing that fails for any reason is
/// `sessions: None`: unknown, which is never "nothing is open".
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let accounts = claude_accounts(pool).await;
    futures_util::future::join_all(accounts.into_iter().map(list_account)).await
}

/// One account's listing, from a run of `claude agents --json` under it.
async fn list_account(
    (account_id, config_dir, env): (Option<String>, PathBuf, Vec<(String, String)>),
) -> AccountListing {
    let sessions = match has_projects(&config_dir) {
        Some(true) => match agents_json(&env).await {
            Some(bytes) => listing_from(&bytes, account_id.as_deref(), &config_dir),
            None => None,
        },
        // No transcript can be under this config dir, so no session of it
        // could be shown. Not asking also keeps `claude` from being started
        // on a `~/.claude-<name>` folder that is no account at all.
        Some(false) => Some(Vec::new()),
        None => None,
    };
    AccountListing {
        account_id,
        sessions,
    }
}

/// Whether a config dir has the `projects` folder transcripts are kept in.
/// `None` when that can't be told, which is not the same as having none.
fn has_projects(config_dir: &Path) -> Option<bool> {
    match std::fs::metadata(config_dir.join("projects")) {
        Ok(meta) => Some(meta.is_dir()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(e) => {
            tracing::debug!("could not look for transcripts in a Claude config dir: {e}");
            None
        }
    }
}

/// The output of `claude agents --json` run with `env` added to the
/// environment. `None` when `claude` can't be started, fails, or takes too long.
async fn agents_json(env: &[(String, String)]) -> Option<Vec<u8>> {
    let output = fleetify_core::process::tokio_command("claude")
        .args(["agents", "--json"])
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();

    let out = match tokio::time::timeout(LIST_TIMEOUT, output).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            tracing::debug!("claude agents --json failed to spawn: {e}");
            return None;
        }
        Err(_) => {
            tracing::debug!("claude agents --json timed out");
            return None;
        }
    };
    if !out.status.success() {
        tracing::debug!("claude agents --json exited {:?}", out.status.code());
        return None;
    }
    Some(out.stdout)
}

/// One account's listing from the output of `claude agents --json`: the
/// sessions that have a transcript under `config_dir`, each with its path.
fn listing_from(
    bytes: &[u8],
    account_id: Option<&str>,
    config_dir: &Path,
) -> Option<Vec<LiveSession>> {
    let origins = origin_conversation_map(config_dir);
    let spares = spare_session_ids(config_dir);
    let Some(sessions) = parse_agents_json(bytes, account_id, &origins, &spares) else {
        tracing::debug!("claude agents --json printed something that is not a listing");
        return None;
    };
    Some(
        sessions
            .into_iter()
            .filter_map(|mut session| {
                let transcript = transcript_in(config_dir, &session.upstream_id, &session.cwd)?;
                session.transcript = Some(transcript);
                Some(session)
            })
            .collect(),
    )
}

/// The transcript of conversation `upstream_id`, started in `cwd`, under one
/// account's config dir. `None` while it doesn't exist.
///
/// The folder is tried as given first and then without trailing separators:
/// a caller may pass `/home/u/p/`, but a drive root must keep its separator
/// (`C:\` is the folder `C--`). The project index and the older folder names
/// come last.
pub fn transcript_in(config_dir: &Path, upstream_id: &str, cwd: &str) -> Option<PathBuf> {
    if upstream_id.is_empty() {
        return None;
    }
    let trimmed = cwd.trim_end_matches(['/', '\\']);
    [Some(cwd), (trimmed != cwd).then_some(trimmed)]
        .into_iter()
        .flatten()
        .find_map(|folder| {
            claude_history::resume_conversation_path_in(config_dir, folder, upstream_id)
        })
        .or_else(|| {
            let file = claude_history::find_claude_project_dir_in(config_dir, cwd)?
                .join(format!("{upstream_id}.jsonl"));
            file.is_file().then_some(file)
        })
}

/// The title of the row that shows a session. The first that exists wins:
/// the title Claude Code gave the conversation, the start of its first
/// prompt, the session's name, the folder's name, a generic label.
pub fn title_for(transcript: Option<&Path>, name: Option<&str>, cwd: &str) -> String {
    if let Some(path) = transcript {
        if let Some(title) = last_ai_title(path) {
            return title;
        }
        if let Some(prompt) = claude_history::first_user_text(path) {
            return prompt_title(&prompt);
        }
    }
    if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
        return name.to_string();
    }
    Path::new(cwd)
        .file_name()
        .map(|folder| folder.to_string_lossy().into_owned())
        .filter(|folder| !folder.is_empty())
        .unwrap_or_else(|| "Terminal session".to_string())
}

/// The `aiTitle` of the last `ai-title` line in a transcript. Claude Code
/// writes a new one as the conversation moves on.
fn last_ai_title(transcript: &Path) -> Option<String> {
    let mut reader = std::io::BufReader::new(std::fs::File::open(transcript).ok()?);
    let mut title = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // A transcript is large and nearly none of its lines is a title, so
        // only a line that mentions the type is parsed.
        let Ok(text) = std::str::from_utf8(&line) else {
            continue;
        };
        if !text.contains("\"ai-title\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("ai-title") {
            continue;
        }
        let ai_title = entry
            .get("aiTitle")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty());
        if let Some(ai_title) = ai_title {
            title = Some(ai_title.to_string());
        }
    }
    title
}

/// A prompt as a title: on one line, and cut with `…` when it is long.
fn prompt_title(prompt: &str) -> String {
    let one_line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= TITLE_PROMPT_CHARS {
        return one_line;
    }
    let mut title: String = one_line.chars().take(TITLE_PROMPT_CHARS).collect();
    title.push('…');
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real output observed on 2026-11-27, with the path shortened.
    const AGENTS: &str = r#"[
 {"id":"8e1d2c3b","cwd":"/home/u/p","kind":"background","startedAt":1795008983777,"sessionId":"8e1d2c3b-4a5f-4e6d-8c7b-9a0f1e2d3c4b","name":"nightly docs refresh","state":"blocked"},
 {"pid":11764,"cwd":"/home/u/p","kind":"interactive","startedAt":1795777741443,"sessionId":"4f2a9c1e-7b3d-4e8a-9c21-5d6e7f8a9b0c","name":"demo-app-07","status":"busy"},
 {"pid":128993,"cwd":"/home/u/p","kind":"interactive","startedAt":1795800000000,"sessionId":"11111111-2222-3333-4444-555555555555","name":"demo-app-fd","status":"idle"}]"#;

    const FORK: &str = "8e1d2c3b-4a5f-4e6d-8c7b-9a0f1e2d3c4b";
    const BUSY: &str = "4f2a9c1e-7b3d-4e8a-9c21-5d6e7f8a9b0c";
    const IDLE: &str = "11111111-2222-3333-4444-555555555555";
    const ORIGIN: &str = "aaaaaaaa-0000-0000-0000-000000000000";

    fn nothing() -> (HashMap<String, String>, HashSet<String>) {
        (HashMap::new(), HashSet::new())
    }

    /// A transcript for `id` in the folder Claude Code keeps for `cwd`.
    fn write_transcript(config_dir: &Path, cwd: &str, id: &str, lines: &[&str]) -> PathBuf {
        let dir = config_dir
            .join("projects")
            .join(claude_history::encode_project_dir(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.jsonl"));
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        path
    }

    fn write_roster(config_dir: &Path, json: &str) {
        let dir = config_dir.join("daemon");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("roster.json"), json).unwrap();
    }

    #[test]
    fn parses_interactive_and_background_entries() {
        let (m, s) = nothing();
        let got = parse_agents_json(AGENTS.as_bytes(), Some("acc1"), &m, &s).expect("a listing");
        let session =
            |id: &str, where_, state, pid, short_id: Option<&str>, name: &str| LiveSession {
                tool: "claude-code",
                upstream_id: id.to_string(),
                cwd: "/home/u/p".to_string(),
                where_,
                state,
                pid,
                short_id: short_id.map(str::to_string),
                name: Some(name.to_string()),
                account_id: Some("acc1".to_string()),
                transcript: None,
            };
        assert_eq!(
            got,
            vec![
                session(
                    FORK,
                    ExternalWhere::Background,
                    ExternalState::Idle,
                    None,
                    Some("8e1d2c3b"),
                    "nightly docs refresh",
                ),
                session(
                    BUSY,
                    ExternalWhere::Terminal,
                    ExternalState::Working,
                    Some(11764),
                    None,
                    "demo-app-07",
                ),
                session(
                    IDLE,
                    ExternalWhere::Terminal,
                    ExternalState::Idle,
                    Some(128993),
                    None,
                    "demo-app-fd",
                ),
            ]
        );

        // No account id to copy.
        let got = parse_agents_json(AGENTS.as_bytes(), None, &m, &s).expect("a listing");
        assert!(got.iter().all(|l| l.account_id.is_none()));
    }

    #[test]
    fn background_fork_reports_its_origin_conversation() {
        let s = HashSet::new();
        let origins = HashMap::from([
            (FORK.to_string(), ORIGIN.to_string()),
            // Only a background session is a fork of another conversation.
            (
                BUSY.to_string(),
                "bbbbbbbb-0000-0000-0000-000000000000".to_string(),
            ),
        ]);
        let got = parse_agents_json(AGENTS.as_bytes(), None, &origins, &s).expect("a listing");
        assert_eq!(got[0].upstream_id, ORIGIN);
        assert_eq!(got[0].short_id.as_deref(), Some("8e1d2c3b"));
        assert_eq!(got[1].upstream_id, BUSY);
        assert_eq!(got[2].upstream_id, IDLE);
    }

    #[test]
    fn spares_and_incomplete_entries_are_skipped() {
        let m = HashMap::new();
        let spares = HashSet::from([FORK.to_string()]);
        let got = parse_agents_json(AGENTS.as_bytes(), None, &m, &spares).expect("a listing");
        let ids: Vec<&str> = got.iter().map(|l| l.upstream_id.as_str()).collect();
        assert_eq!(ids, [BUSY, IDLE]);

        let (m, s) = nothing();
        let listing = r#"[
            {"pid":1,"cwd":"/a","kind":"interactive","status":"idle"},
            {"pid":2,"kind":"interactive","sessionId":"no-cwd","status":"idle"},
            {"pid":3,"cwd":"","kind":"interactive","sessionId":"empty-cwd","status":"idle"},
            {"pid":4,"cwd":"/a","sessionId":"no-kind","status":"idle"},
            {"pid":5,"cwd":"/a","kind":"daemon","sessionId":"other-kind"},
            "not an entry",
            {"pid":"7","cwd":"/a","kind":"interactive","sessionId":"kept","name":"  ","status":"busy"}
        ]"#;
        let got = parse_agents_json(listing.as_bytes(), None, &m, &s).expect("a listing");
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].upstream_id, "kept");
        // A field of the wrong type costs only that field.
        assert_eq!(got[0].pid, None);
        assert_eq!(got[0].name, None);
    }

    #[test]
    fn invalid_json_is_unknown() {
        let (m, s) = nothing();
        assert!(parse_agents_json(b"oops", None, &m, &s).is_none());
        assert!(parse_agents_json(b"", None, &m, &s).is_none());
        assert!(parse_agents_json(br#"{"error":"not signed in"}"#, None, &m, &s).is_none());
        // An empty listing is known: nothing is open.
        assert_eq!(parse_agents_json(b"[]", None, &m, &s), Some(Vec::new()));
    }

    #[test]
    fn state_mapping() {
        assert_eq!(map_state(Some("busy"), None, false), ExternalState::Working);
        assert_eq!(map_state(Some("idle"), None, false), ExternalState::Idle);
        assert_eq!(
            map_state(Some("waiting"), None, false),
            ExternalState::NeedsYou
        );
        assert_eq!(map_state(None, Some("blocked"), false), ExternalState::Idle);
        assert_eq!(
            map_state(None, Some("blocked"), true),
            ExternalState::NeedsYou
        );
        assert_eq!(map_state(None, None, false), ExternalState::Working);

        assert_eq!(
            map_state(None, Some("waiting"), false),
            ExternalState::NeedsYou
        );
        for done in ["done", "stopped", "completed", "failed", "error"] {
            assert_eq!(map_state(Some(done), None, false), ExternalState::Idle);
            assert_eq!(map_state(None, Some(done), false), ExternalState::Idle);
        }
        assert_eq!(
            map_state(None, Some("running"), false),
            ExternalState::Working
        );
    }

    #[test]
    fn an_entry_that_waits_for_something_needs_you() {
        let (m, s) = nothing();
        let listing = r#"[
            {"id":"aaaaaaaa","cwd":"/a","kind":"background","sessionId":"asks","state":"blocked","waitingFor":"permission"},
            {"id":"bbbbbbbb","cwd":"/a","kind":"background","sessionId":"rests","state":"blocked","waitingFor":null}
        ]"#;
        let got = parse_agents_json(listing.as_bytes(), None, &m, &s).expect("a listing");
        assert_eq!(got[0].state, ExternalState::NeedsYou);
        assert_eq!(got[1].state, ExternalState::Idle);
    }

    #[test]
    fn origin_id_parses_from_transcript_path_or_bare_uuid() {
        let uuid = "9277b016-9e92-47a5-9dbd-224598bd21d5";
        // From a full transcript path (the roster's launch.sessionId shape).
        assert_eq!(
            origin_id_from_path(&format!(
                "/Users/me/.claude/projects/-Users-me-proj/{uuid}.jsonl"
            )),
            Some(uuid.to_string())
        );
        // From a bare uuid.
        assert_eq!(origin_id_from_path(uuid), Some(uuid.to_string()));
        // Non-uuid junk → None.
        assert_eq!(origin_id_from_path("/tmp/notauuid.jsonl"), None);
        assert_eq!(origin_id_from_path(""), None);
    }

    #[test]
    fn roster_links_forks_to_their_conversation_and_names_spares() {
        let config = tempfile::tempdir().unwrap();
        let spare = "cccccccc-0000-0000-0000-000000000000";
        let fresh = "dddddddd-0000-0000-0000-000000000000";
        write_roster(
            config.path(),
            &format!(
                r#"{{"proto":1,"workers":{{
                "w1":{{"sessionId":"{FORK}","dispatch":{{"source":"slash","launch":{{"mode":"resume","sessionId":"/home/u/.claude/projects/-home-u-p/{ORIGIN}.jsonl"}}}}}},
                "w2":{{"sessionId":"{spare}","dispatch":{{"source":"spare"}}}},
                "w3":{{"sessionId":"{fresh}","dispatch":{{"source":"cli","launch":{{"mode":"new"}}}}}},
                "w4":{{"sessionId":"{BUSY}","dispatch":{{"source":"slash","launch":{{"mode":"resume","sessionId":"{BUSY}"}}}}}}
            }}}}"#
            ),
        );
        assert_eq!(
            origin_conversation_map(config.path()),
            HashMap::from([(FORK.to_string(), ORIGIN.to_string())])
        );
        assert_eq!(
            spare_session_ids(config.path()),
            HashSet::from([spare.to_string()])
        );

        // A config dir without a roster: nothing is a fork, nothing is a spare.
        let bare = tempfile::tempdir().unwrap();
        assert!(origin_conversation_map(bare.path()).is_empty());
        assert!(spare_session_ids(bare.path()).is_empty());
        write_roster(bare.path(), "not json");
        assert!(origin_conversation_map(bare.path()).is_empty());
        assert!(spare_session_ids(bare.path()).is_empty());
    }

    #[test]
    fn transcript_in_finds_folders_with_spaces_unicode_and_trailing_slash() {
        let config = tempfile::tempdir().unwrap();
        let cwd = "/tmp/My Proj/çalışma";
        // The folder name Claude Code gives this project.
        assert_eq!(
            claude_history::encode_project_dir(cwd),
            "-tmp-My-Proj--al--ma"
        );
        let path = write_transcript(config.path(), cwd, BUSY, &["{}"]);

        assert_eq!(
            transcript_in(config.path(), BUSY, "/tmp/My Proj/çalışma/"),
            Some(path.clone())
        );
        assert_eq!(transcript_in(config.path(), BUSY, cwd), Some(path));

        // A session with no message yet has no transcript.
        assert_eq!(transcript_in(config.path(), IDLE, cwd), None);
        assert_eq!(transcript_in(config.path(), "", cwd), None);
        // Another account's config dir doesn't hold it.
        let other = tempfile::tempdir().unwrap();
        assert_eq!(transcript_in(other.path(), BUSY, cwd), None);
    }

    #[test]
    fn transcript_in_tries_the_folder_as_given_before_trimming_it() {
        // A drive root keeps its separator: `C:\` is `C--`, and `C:` would
        // be `C-`.
        let config = tempfile::tempdir().unwrap();
        let path = write_transcript(config.path(), "C:\\", BUSY, &["{}"]);
        assert!(path.parent().unwrap().ends_with("C--"));
        assert_eq!(transcript_in(config.path(), BUSY, "C:\\"), Some(path));
    }

    #[test]
    fn transcript_in_follows_the_project_index_when_the_folder_name_differs() {
        let config = tempfile::tempdir().unwrap();
        let dir = config.path().join("projects").join("a-name-of-its-own");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("sessions-index.json"),
            r#"{"originalPath":"/home/u/p"}"#,
        )
        .unwrap();
        let path = dir.join(format!("{BUSY}.jsonl"));
        std::fs::write(&path, "{}\n").unwrap();

        assert_eq!(transcript_in(config.path(), BUSY, "/home/u/p"), Some(path));
        // The index names the folder, but this conversation isn't in it.
        assert_eq!(transcript_in(config.path(), IDLE, "/home/u/p"), None);
    }

    #[test]
    fn a_listing_keeps_the_sessions_that_have_a_transcript() {
        let config = tempfile::tempdir().unwrap();
        write_roster(
            config.path(),
            &format!(
                r#"{{"workers":{{"w1":{{"sessionId":"{FORK}","dispatch":{{"source":"slash","launch":{{"mode":"resume","sessionId":"/home/u/.claude/projects/-home-u-p/{ORIGIN}.jsonl"}}}}}}}}}}"#
            ),
        );
        // The fork's own transcript starts empty; the conversation is in its
        // origin's. The idle session has no message yet, so no transcript.
        let origin = write_transcript(config.path(), "/home/u/p", ORIGIN, &["{}"]);
        let busy = write_transcript(config.path(), "/home/u/p", BUSY, &["{}"]);

        let got =
            listing_from(AGENTS.as_bytes(), Some("system"), config.path()).expect("a listing");
        let found: Vec<(&str, Option<&Path>)> = got
            .iter()
            .map(|l| (l.upstream_id.as_str(), l.transcript.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                (ORIGIN, Some(origin.as_path())),
                (BUSY, Some(busy.as_path()))
            ]
        );
        assert!(got
            .iter()
            .all(|l| l.account_id.as_deref() == Some("system")));

        // Unreadable output stays unknown; it is not an empty listing.
        assert!(listing_from(b"oops", Some("system"), config.path()).is_none());
    }

    #[test]
    fn only_a_config_dir_with_a_projects_folder_can_hold_sessions() {
        let config = tempfile::tempdir().unwrap();
        // A `~/.claude-<name>` folder that is no account, or one never used.
        assert_eq!(has_projects(config.path()), Some(false));
        assert_eq!(has_projects(&config.path().join("missing")), Some(false));

        std::fs::write(config.path().join("projects"), "").unwrap();
        assert_eq!(has_projects(config.path()), Some(false));

        std::fs::remove_file(config.path().join("projects")).unwrap();
        std::fs::create_dir(config.path().join("projects")).unwrap();
        assert_eq!(has_projects(config.path()), Some(true));
    }

    #[test]
    fn title_prefers_ai_title_then_first_prompt_then_name_then_folder() {
        let dir = tempfile::tempdir().unwrap();
        let prompt = r#"{"type":"user","message":{"content":"make the button blue"}}"#;

        let titled = dir.path().join("titled.jsonl");
        std::fs::write(
            &titled,
            [
                prompt,
                r#"{"type":"ai-title","aiTitle":"Blue button","sessionId":"s"}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"\"ai-title\" is not this line's type"}]}}"#,
                r#"{"type":"ai-title","aiTitle":"Fix login flow","sessionId":"s"}"#,
                r#"{"type":"user","message":{"content":"thanks"}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        assert_eq!(
            title_for(Some(&titled), Some("demo-app-07"), "/home/u/p"),
            "Fix login flow"
        );

        let untitled = dir.path().join("untitled.jsonl");
        std::fs::write(&untitled, format!("{prompt}\n")).unwrap();
        assert_eq!(
            title_for(Some(&untitled), Some("demo-app-07"), "/home/u/p"),
            "make the button blue"
        );

        assert_eq!(
            title_for(None, Some("demo-app-07"), "/home/u/p"),
            "demo-app-07"
        );
        assert_eq!(title_for(None, None, "/home/u/p"), "p");
    }

    #[test]
    fn title_cuts_a_long_first_prompt_to_one_line_of_60_characters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");

        // 26 × 3 = 78 characters, and `ç` is two bytes.
        let long = "aç ".repeat(26);
        std::fs::write(
            &path,
            format!(r#"{{"type":"user","message":{{"content":"{long}"}}}}"#),
        )
        .unwrap();
        let title = title_for(Some(&path), None, "/home/u/p");
        assert_eq!(title, format!("{}…", "aç ".repeat(20)));
        assert_eq!(title.chars().count(), 61);

        // Exactly 60 characters fit.
        let exact = "x".repeat(60);
        std::fs::write(
            &path,
            format!(r#"{{"type":"user","message":{{"content":"{exact}"}}}}"#),
        )
        .unwrap();
        assert_eq!(title_for(Some(&path), None, "/home/u/p"), exact);

        // A prompt of several lines makes a one-line title.
        std::fs::write(
            &path,
            r#"{"type":"user","message":{"content":"fix this:\n\n  the login\tpage"}}"#,
        )
        .unwrap();
        assert_eq!(
            title_for(Some(&path), None, "/home/u/p"),
            "fix this: the login page"
        );
    }

    #[test]
    fn title_falls_back_when_the_transcript_has_nothing_to_show() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(
            &path,
            [
                r#"{"type":"ai-title","aiTitle":"  ","sessionId":"s"}"#,
                r#"{"type":"user","message":{"content":"<command-name>/clear</command-name>"}}"#,
                "not json",
            ]
            .join("\n"),
        )
        .unwrap();
        assert_eq!(title_for(Some(&path), Some("named"), "/home/u/p"), "named");

        let missing = dir.path().join("missing.jsonl");
        assert_eq!(
            title_for(Some(&missing), Some("named"), "/home/u/p"),
            "named"
        );

        assert_eq!(title_for(None, Some("  "), "/home/u/p/"), "p");
        assert_eq!(title_for(None, None, ""), "Terminal session");
        assert_eq!(title_for(None, None, "/"), "Terminal session");
    }

    /// Points the home folder at a temp dir under the crate's environment
    /// lock, and puts the old values back on drop, before the lock is
    /// released.
    struct PinnedHome {
        prev: Vec<(&'static str, Option<std::ffi::OsString>)>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl PinnedHome {
        fn new(home: &Path) -> Self {
            let lock = crate::test_support::home_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let prev = ["HOME", "USERPROFILE"]
                .into_iter()
                .map(|key| (key, std::env::var_os(key)))
                .collect();
            std::env::set_var("HOME", home);
            std::env::set_var("USERPROFILE", home);
            Self { prev, _lock: lock }
        }
    }

    impl Drop for PinnedHome {
        fn drop(&mut self) {
            for (key, value) in self.prev.drain(..) {
                match value {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    // The lock serialises changes to the environment against the other
    // tests; the awaited database calls never contend on it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn claude_accounts_lists_system_discovered_and_managed_accounts() {
        let home = tempfile::tempdir().unwrap();
        let _pin = PinnedHome::new(home.path());
        // Two config dirs the user made with CLAUDE_CONFIG_DIR, and a file
        // that only looks like one.
        std::fs::create_dir_all(home.path().join(".claude-work")).unwrap();
        std::fs::create_dir_all(home.path().join(".claude-2")).unwrap();
        std::fs::write(home.path().join(".claude-notes"), "").unwrap();

        let managed = home.path().join("accounts").join("claude-code").join("m1");
        let legacy = home.path().join("accounts").join("claude").join("m2");
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let rows: [(&str, &str, &str, Option<&Path>, &str); 5] = [
            ("m2", "claude", "cli", Some(&legacy), "2026-01-02T00:00:00Z"),
            (
                "m1",
                "claude-code",
                "cli",
                Some(&managed),
                "2026-01-01T00:00:00Z",
            ),
            // No config dir on record, another CLI, and an API key.
            ("m3", "claude-code", "cli", None, "2026-01-03T00:00:00Z"),
            (
                "c1",
                "codex-cli",
                "cli",
                Some(&managed),
                "2026-01-04T00:00:00Z",
            ),
            ("h1", "anthropic", "http", None, "2026-01-05T00:00:00Z"),
        ];
        for (id, provider, kind, home_dir, created_at) in rows {
            sqlx::query(
                "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
                 VALUES (?,'u1',?,?,?,?,0,?)",
            )
            .bind(id)
            .bind(provider)
            .bind(id)
            .bind(kind)
            .bind(home_dir.map(|p| p.to_string_lossy().into_owned()))
            .bind(created_at)
            .execute(&pool)
            .await
            .expect("insert account row");
        }

        let config_dir = |dir: &Path| {
            vec![(
                "CLAUDE_CONFIG_DIR".to_string(),
                dir.to_string_lossy().into_owned(),
            )]
        };
        let got = claude_accounts(&pool).await;
        assert_eq!(
            got,
            vec![
                (
                    Some("system".to_string()),
                    home.path().join(".claude"),
                    Vec::new()
                ),
                (
                    Some("dir:.claude-2".to_string()),
                    home.path().join(".claude-2"),
                    config_dir(&home.path().join(".claude-2")),
                ),
                (
                    Some("dir:.claude-work".to_string()),
                    home.path().join(".claude-work"),
                    config_dir(&home.path().join(".claude-work")),
                ),
                (
                    Some("m1".to_string()),
                    managed.clone(),
                    config_dir(&managed)
                ),
                (Some("m2".to_string()), legacy.clone(), config_dir(&legacy)),
            ]
        );

        // A turn Fleetify runs for a row of that account gets the same env,
        // so it resumes in the config dir the session was listed from.
        for (id, _, env) in &got {
            assert_eq!(
                &accounts::resolve_env(&pool, "claude-code", id.as_deref(), "u1").await,
                env,
                "{id:?}"
            );
        }
    }
}
