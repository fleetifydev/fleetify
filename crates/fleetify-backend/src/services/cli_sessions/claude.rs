//! The Claude Code adapter: which Claude Code sessions are open outside
//! Fleetify, under every Claude account, and where each one's transcript is.
//!
//! Claude Code lists its live sessions with `claude agents --json` (checked
//! against 2.1.332): a JSON array with one entry per session. An interactive
//! entry carries `pid` and `status`; a background entry carries `id` (its
//! short id) and `state`.
//!
//! A print-mode run (`claude -p`) is listed too while it runs, as an
//! interactive entry that is `busy`. Fleetify's own turns and helper runs
//! are such runs: the listing leaves them out by their process id
//! ([`spawned`]).

use std::collections::HashSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sqlx::SqlitePool;

use super::{spawned, transcript, AccountListing, ExternalState, ExternalWhere, LiveSession};
use crate::models::account::SYSTEM_ACCOUNT_ID;
use crate::services::{accounts, claude_history};

/// The provider, as in `sessions.tool`, and as the accounts know it. The
/// variable that points it at a config dir, and the name of the System
/// account's, are the accounts' ([`accounts::config_dir_spec`]).
pub(super) const TOOL: &str = "claude-code";

/// How long one account's listing may take before it counts as unknown:
/// for the poller, and for the guard before a turn.
pub(super) const LIST_TIMEOUT: Duration = Duration::from_secs(8);

/// A first prompt longer than this is cut when it becomes a title.
const TITLE_PROMPT_CHARS: usize = 60;

/// What Claude Code stamps on the transcript entries of a session someone
/// runs in a terminal (`entrypoint`).
const INTERACTIVE_ENTRYPOINT: &str = "cli";

/// What it stamps on those of a print-mode or SDK run: `claude -p`, a
/// script, another tool.
const PRINT_ENTRYPOINT: &str = "sdk-cli";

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
/// Every entry is the conversation its own `sessionId` names, a background
/// one too. A session that was sent to the background (`/bg`) goes on in a
/// transcript of its own, under its own id, and that is the conversation
/// that is running. The one it was detached from stays as it was at that
/// moment: a row that showed it instead would show a file that no longer
/// grows, and a turn that resumed it would lose the background work.
///
/// `spares` names the pool workers that are no conversation at all, from
/// the account's roster. An entry is read field by field, so a field of an
/// unexpected type costs that field, never the whole listing.
///
/// An entry that names its conversation (`sessionId`) is kept, whatever
/// else it says or leaves out: that conversation is open, and unknown is
/// never read as closed. One of a kind this has no name for (a future IDE
/// or remote holder, say) counts as held by a terminal, and one that gives
/// no folder has an empty `cwd`. Neither is `surfaceable`: no row is made
/// of it. Only an entry that names no conversation is dropped.
pub fn parse_agents_json(
    bytes: &[u8],
    account_id: Option<&str>,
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
            let session_id = text("sessionId")?;
            if spares.contains(session_id) {
                return None;
            }
            let (where_, known_kind) = match text("kind") {
                Some("interactive") => (ExternalWhere::Terminal, true),
                Some("background") => (ExternalWhere::Background, true),
                _ => (ExternalWhere::Terminal, false),
            };
            let cwd = text("cwd");
            let waiting_for = entry.get("waitingFor").is_some_and(|v| !v.is_null());
            Some(LiveSession {
                tool: TOOL,
                upstream_id: session_id.to_string(),
                cwd: cwd.unwrap_or_default().to_string(),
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
                known_kind,
                surfaceable: known_kind && cwd.is_some(),
            })
        })
        .collect();
    Some(sessions)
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

/// One Claude account as `(account_id, config_dir, env)`: the id as in
/// `sessions.account_id`, the folder its transcripts and roster are in, and
/// what to add to the environment so `claude` runs under it.
pub type ClaudeAccount = (Option<String>, PathBuf, Vec<(String, String)>);

/// Every Claude account ([`ClaudeAccount`]), and why some couldn't be read
/// when they couldn't.
///
/// Claude accounts are config dirs, not home folders. Each entry's `env` is
/// what [`accounts::resolve_env`] returns for its id, so a turn Fleetify runs
/// for a row made from a listing resumes where that listing found it.
///
/// 1. System, the login in `~/.claude`, or where `CLAUDE_CONFIG_DIR` points
///    when Fleetify's environment sets it ([`accounts::system_config_dir`]):
///    a `claude` started with no account of its own inherits it. Its id is
///    explicit, because a row without an account follows the user's main
///    account, which may be another one.
/// 2. The `~/.claude-<name>` dirs the user made with `CLAUDE_CONFIG_DIR`.
///    Looking for them reads the home folder, which is done on the
///    blocking pool.
/// 3. The accounts added in Fleetify.
///
/// When `CLAUDE_CONFIG_DIR` points at one of those `~/.claude-<name>` dirs,
/// however it spells it, System and that dir are one account. It is listed
/// once, under the dir's id (`dir:.claude-<name>`), which runs `claude`
/// with the variable set ([`accounts::resolve_env`]): a row listed under it
/// resumes there whatever Fleetify's environment says at the next start.
/// Under System's id it would resume in `~/.claude` once the variable is
/// gone.
///
/// When the dirs or the accounts can't be read, why comes second: the list
/// is short of them, which no caller may take for "there are none"
/// ([`list_live`]).
pub async fn claude_accounts(pool: &SqlitePool) -> (Vec<ClaudeAccount>, Option<String>) {
    // What `accounts::resolve_env` sets for an account with a config dir of
    // its own.
    let env_for = |dir: &Path| -> Vec<(String, String)> {
        accounts::config_dir_spec(TOOL)
            .map(|(env_var, _)| vec![(env_var.to_string(), dir.to_string_lossy().into_owned())])
            .unwrap_or_default()
    };

    let override_dir = accounts::config_dir_override(TOOL);
    let discovered = off_runtime(move || {
        let discovered = accounts::discovered_config_dirs(TOOL);
        // Both sides as the disk resolves them: `..`, links, a trailing `/`.
        let system_is_discovered = override_dir.is_some_and(|dir| {
            let dir = fleetify_core::canonicalize_or_keep(&dir);
            discovered
                .iter()
                .any(|(_, found, _)| fleetify_core::canonicalize_or_keep(found) == dir)
        });
        (discovered, system_is_discovered)
    })
    .await;

    let mut found = Vec::new();
    let system_is_discovered = matches!(discovered, Ok((_, true)));
    if let Some(dir) = accounts::system_config_dir(TOOL).filter(|_| !system_is_discovered) {
        found.push((Some(SYSTEM_ACCOUNT_ID.to_string()), dir, Vec::new()));
    }
    let mut unread = Vec::new();
    match discovered {
        Ok((discovered, _)) => {
            for (name, dir, _) in discovered {
                let env = env_for(&dir);
                found.push((
                    Some(format!("{}{name}", accounts::DISCOVERED_PREFIX)),
                    dir,
                    env,
                ));
            }
        }
        Err(e) => unread.push(format!(
            "could not look for the ~/.claude-<name> config dirs: {e}"
        )),
    }
    let managed: Result<Vec<(String, String)>, _> = sqlx::query_as(
        "SELECT id, home_dir FROM accounts \
         WHERE provider_id IN ('claude','claude-code') AND home_dir IS NOT NULL \
         ORDER BY created_at, id",
    )
    .fetch_all(pool)
    .await;
    match managed {
        Ok(managed) => {
            for (id, home_dir) in managed {
                let dir = PathBuf::from(home_dir);
                let env = env_for(&dir);
                found.push((Some(id), dir, env));
            }
        }
        Err(e) => unread.push(format!(
            "could not read the Claude accounts added in Fleetify: {e}"
        )),
    }
    let unread = (!unread.is_empty()).then(|| unread.join("; "));
    if let Some(why) = &unread {
        tracing::debug!("{why}");
    }
    (found, unread)
}

/// What is open outside Fleetify under every Claude account: one listing per
/// account of [`claude_accounts`], in its order.
///
/// Every session Claude Code lists is in it, with its transcript where one
/// is found (`listing_from`). A listing that fails for any reason is
/// `sessions: None`: unknown, which is never "nothing is open".
///
/// When some accounts couldn't be read, one more listing comes last: one
/// that speaks for no account in particular, unknown, and says why. A row
/// of such an account has no listing of its own, and neither has a row
/// that follows the main account. Without it, every listing would count as
/// succeeded, which closes such a row and clears a turn on it
/// (`reconcile::listed_for_certain`). With it, what is open for those rows
/// is unknown, as it is.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let (accounts, unread) = claude_accounts(pool).await;
    let mut listings = futures_util::future::join_all(accounts.into_iter().map(list_account)).await;
    if let Some(why) = unread {
        listings.push(AccountListing {
            account_id: None,
            sessions: Err(why),
        });
    }
    listings
}

/// One account's listing, from a run of `claude agents --json` under it.
/// A listing that fails says why ([`AccountListing::sessions`]), on every
/// run at debug level: the poller says it louder when it starts to fail.
async fn list_account((account_id, config_dir, env): ClaudeAccount) -> AccountListing {
    let sessions = sessions_under(account_id.as_deref(), &config_dir, &env).await;
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Claude Code's sessions failed: {why}");
    }
    AccountListing {
        account_id,
        sessions,
    }
}

/// The sessions open under one account, or why they can't be listed.
///
/// What reads the disk runs on the blocking pool: the look for the
/// `projects` folder, and once `claude agents` has answered, the roster,
/// the parse and the transcript lookups ([`listing_from`]). The poller's
/// task and a send's guard wait for it without holding a worker of the
/// async runtime, and the guard's timeout can give up on it.
async fn sessions_under(
    account_id: Option<&str>,
    config_dir: &Path,
    env: &[(String, String)],
) -> Result<Vec<LiveSession>, String> {
    let dir = config_dir.to_path_buf();
    if !off_runtime(move || has_projects(&dir)).await?? {
        // No transcript is under this config dir, so it holds no
        // conversation a row could show or a turn of Fleetify's could
        // continue. Not asking also keeps `claude` from being started on a
        // `~/.claude-<name>` folder that is no account at all.
        return Ok(Vec::new());
    }
    // Before `claude` starts: a process of Fleetify's that ends while the
    // listing runs is left out all the same.
    let since = spawned::since_now();
    let bytes = agents_json(env).await?;
    let (account_id, config_dir) = (account_id.map(str::to_string), config_dir.to_path_buf());
    off_runtime(move || listing_from(&bytes, account_id.as_deref(), &config_dir, since))
        .await?
        .ok_or_else(|| "`claude agents --json` printed something that is not a listing".to_string())
}

/// `work`, run on the blocking pool: it reads the disk. An error when it
/// could not be finished (it panicked).
async fn off_runtime<T, W>(work: W) -> Result<T, String>
where
    T: Send + 'static,
    W: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("the listing's work on the disk could not be finished: {e}"))
}

/// Whether a config dir has the `projects` folder transcripts are kept in.
/// An error when that can't be told, which is not the same as having none.
fn has_projects(config_dir: &Path) -> Result<bool, String> {
    match std::fs::metadata(config_dir.join("projects")) {
        Ok(meta) => Ok(meta.is_dir()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!(
            "could not look for transcripts in its config dir: {e}"
        )),
    }
}

/// The output of `claude agents --json` run with `env` added to the
/// environment, or why there is none: `claude` can't be started, fails, or
/// takes too long.
///
/// Only its stdout is read. Its stderr goes nowhere: `Command::output`
/// would pipe it into memory whatever the command said, so the child is
/// spawned and waited for instead. Like every `claude` Fleetify starts, it
/// inherits nothing that says Fleetify runs inside a Claude Code session
/// ([`spawned::clear_session_env`]). One that takes too long is killed.
async fn agents_json(env: &[(String, String)]) -> Result<Vec<u8>, String> {
    let mut cmd = fleetify_core::process::tokio_command("claude");
    cmd.args(["agents", "--json"])
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    spawned::clear_session_env(&mut cmd);
    let child = cmd
        .spawn()
        .map_err(|e| format!("`claude agents --json` could not be started: {e}"))?;

    // On a timeout the child is dropped with the future, and killed.
    let out = match tokio::time::timeout(LIST_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            return Err(format!(
                "`claude agents --json` could not be waited for: {e}"
            ))
        }
        Err(_) => {
            return Err(format!(
                "`claude agents --json` took longer than {} s",
                LIST_TIMEOUT.as_secs()
            ))
        }
    };
    if !out.status.success() {
        return Err(format!("`claude agents --json` ended with {}", out.status));
    }
    Ok(out.stdout)
}

/// One account's listing from the output of `claude agents --json`: every
/// session in it, each with its transcript under `config_dir` when one is
/// found there.
///
/// Every session of the user's, that is. Claude Code also lists a running
/// `claude -p` as one, with `"kind":"interactive"`, and that is how
/// Fleetify runs its own turns and helper runs. An entry whose process
/// Fleetify started ([`spawned`]) is left out here, before the rows and the
/// guard read the listing: a running turn would otherwise mark its own row
/// as open in a terminal, and tie it to one for good.
///
/// `since` is when the listing started, taken before `claude agents` was:
/// an entry is Fleetify's when its process was registered at any moment
/// from then on. `claude agents` may read what is open while a turn's CLI
/// still runs, and the turn may be over, its CLI reaped and no longer
/// registered, by the time this reads the output.
///
/// A session without a transcript stays in the listing. It is open all the
/// same, and what is open is what the guard and the closing of rows go by:
/// left out, a conversation a terminal holds would count as closed, and a
/// turn of Fleetify's could write into it. Only making a row for a session
/// waits for its transcript ([`super::reconcile`]). A session has none when
/// nobody has sent it a message yet, and when Claude Code keeps the file
/// under another project folder than the one [`transcript_in`] looks in.
pub(super) fn listing_from(
    bytes: &[u8],
    account_id: Option<&str>,
    config_dir: &Path,
    since: spawned::Since,
) -> Option<Vec<LiveSession>> {
    let spares = spare_session_ids(config_dir);
    let mut sessions = parse_agents_json(bytes, account_id, &spares)?;
    sessions.retain(|session| !is_fleetifys_own(session, since));
    for session in &mut sessions {
        session.transcript = transcript_in(config_dir, &session.upstream_id, &session.cwd);
    }
    Some(sessions)
}

/// Whether a listed entry is a `claude` process Fleetify started itself: a
/// turn it runs, or a helper run, registered at any moment since the
/// listing started. Told by the entry's process id. A background entry has
/// none, and the supervisor's processes are never Fleetify's.
fn is_fleetifys_own(session: &LiveSession, since: spawned::Since) -> bool {
    session
        .pid
        .and_then(|pid| u32::try_from(pid).ok())
        .is_some_and(|pid| spawned::was_spawned_since(pid, since))
}

/// The transcript of conversation `upstream_id`, started in `cwd`, under one
/// account's config dir. `None` while it doesn't exist.
///
/// The folder is tried as given first and then without trailing separators:
/// a caller may pass `/home/u/p/`, but a drive root must keep its separator
/// (`C:\` is the folder `C--`). The project index and the older folder names
/// come last.
///
/// Only the project folder of `cwd` is looked in. Claude Code may keep the
/// file under another one: a conversation resumed from another folder (a
/// worktree, say) stays where it was started, and a long path is cut short
/// and hashed. Finding it there would not help. A row is made from what
/// this returns, in the folder `cwd`, and before each turn the Claude
/// bridge looks for the transcript in that folder's project folder alone
/// (`ClaudeBridge::send_message`). A row for a file kept elsewhere would
/// mirror the conversation and fail every turn on it. So such a session has
/// no transcript here, and gets no row.
///
/// A session whose listing gave no folder (`cwd` empty) has none either:
/// there is no project folder of it to look in.
pub fn transcript_in(config_dir: &Path, upstream_id: &str, cwd: &str) -> Option<PathBuf> {
    if upstream_id.is_empty() || cwd.is_empty() {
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

/// Whether `transcript` is that of a session someone runs in a terminal,
/// going by the newest entry that says how its CLI was started
/// ([`transcript::newest_entrypoint`]). Not so for a print-mode or SDK run
/// (`PRINT_ENTRYPOINT` and the like), and not for a transcript that
/// doesn't say.
///
/// A row is made only for such a session ([`super::reconcile`]). Claude
/// Code lists a running `claude -p` beside the sessions in terminals, as
/// one of them, and a script's or another tool's run is no conversation
/// someone has open. Fleetify's own runs never get this far: the listing
/// leaves them out by process id ([`spawned`]).
///
/// This reads the transcript: call it from a blocking task.
pub fn is_interactive(transcript: &Path) -> bool {
    match transcript::newest_entrypoint(transcript).as_deref() {
        Some(INTERACTIVE_ENTRYPOINT) => true,
        Some(PRINT_ENTRYPOINT) | None => false,
        Some(other) => {
            tracing::debug!(
                entrypoint = other,
                "a transcript says its CLI was started another way than from a terminal"
            );
            false
        }
    }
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

    /// The real output observed on 2026-11-27, with the path shortened and
    /// the ids and names invented.
    const AGENTS: &str = r#"[
 {"id":"8e1d2c3b","cwd":"/home/u/p","kind":"background","startedAt":1795008983777,"sessionId":"8e1d2c3b-4a5f-4e6d-8c7b-9a0f1e2d3c4b","name":"nightly docs refresh","state":"blocked"},
 {"pid":11764,"cwd":"/home/u/p","kind":"interactive","startedAt":1795777741443,"sessionId":"4f2a9c1e-7b3d-4e8a-9c21-5d6e7f8a9b0c","name":"demo-app-07","status":"busy"},
 {"pid":128993,"cwd":"/home/u/p","kind":"interactive","startedAt":1795800000000,"sessionId":"11111111-2222-3333-4444-555555555555","name":"demo-app-fd","status":"idle"}]"#;

    const BG: &str = "8e1d2c3b-4a5f-4e6d-8c7b-9a0f1e2d3c4b";
    const BUSY: &str = "4f2a9c1e-7b3d-4e8a-9c21-5d6e7f8a9b0c";
    const IDLE: &str = "11111111-2222-3333-4444-555555555555";
    /// The conversation the roster says [`BG`] was detached from.
    const ORIGIN: &str = "aaaaaaaa-0000-0000-0000-000000000000";

    /// A roster that names no spare worker.
    fn no_spares() -> HashSet<String> {
        HashSet::new()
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
        let s = no_spares();
        let got = parse_agents_json(AGENTS.as_bytes(), Some("acc1"), &s).expect("a listing");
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
                known_kind: true,
                surfaceable: true,
            };
        assert_eq!(
            got,
            vec![
                session(
                    BG,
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
        let got = parse_agents_json(AGENTS.as_bytes(), None, &s).expect("a listing");
        assert!(got.iter().all(|l| l.account_id.is_none()));
    }

    #[test]
    fn the_spare_workers_are_skipped() {
        let spares = HashSet::from([BG.to_string()]);
        let got = parse_agents_json(AGENTS.as_bytes(), None, &spares).expect("a listing");
        let ids: Vec<&str> = got.iter().map(|l| l.upstream_id.as_str()).collect();
        assert_eq!(ids, [BUSY, IDLE]);
    }

    /// L-6: an entry that names its conversation is open, whatever else it
    /// says or leaves out. One of a kind the adapter has no name for (a
    /// future IDE or remote holder, say), or one that gives no folder,
    /// counts as held by a terminal, with no folder where it gave none.
    /// Only an entry that names no conversation is dropped.
    #[test]
    fn an_entry_is_dropped_only_when_it_names_no_conversation() {
        let s = no_spares();
        let listing = r#"[
            {"pid":1,"cwd":"/a","kind":"interactive","status":"idle"},
            {"pid":2,"kind":"interactive","sessionId":"no-cwd","status":"idle"},
            {"pid":3,"cwd":"","kind":"background","sessionId":"empty-cwd","state":"blocked"},
            {"pid":4,"cwd":"/a","sessionId":"no-kind","status":"idle"},
            {"pid":5,"cwd":"/a","kind":"daemon","sessionId":"other-kind"},
            {"pid":6,"cwd":"/a","kind":"interactive","sessionId":"","status":"idle"},
            {"pid":7,"cwd":"/a","kind":"interactive","sessionId":7,"status":"idle"},
            "not an entry",
            {"pid":"8","cwd":"/a","kind":"interactive","sessionId":"kept","name":"  ","status":"busy"}
        ]"#;
        let got = parse_agents_json(listing.as_bytes(), None, &s).expect("a listing");
        let seen: Vec<(&str, ExternalWhere, &str, ExternalState, bool, bool)> = got
            .iter()
            .map(|l| {
                let id = l.upstream_id.as_str();
                let (kind, row) = (l.known_kind, l.surfaceable);
                (id, l.where_, l.cwd.as_str(), l.state, kind, row)
            })
            .collect();
        use ExternalState::{Idle, Working};
        use ExternalWhere::{Background, Terminal};
        // Only an entry whose kind and folder are known can make a row. The
        // kind is kept apart from the folder: Fleetify can make a terminal
        // or the background let go, whatever folder it gave.
        assert_eq!(
            seen,
            [
                ("no-cwd", Terminal, "", Idle, true, false),
                ("empty-cwd", Background, "", Idle, true, false),
                ("no-kind", Terminal, "/a", Idle, false, false),
                ("other-kind", Terminal, "/a", Working, false, false),
                ("kept", Terminal, "/a", Working, true, true),
            ]
        );
        // A field of the wrong type costs only that field.
        let kept = &got[4];
        assert_eq!(kept.pid, None);
        assert_eq!(kept.name, None);
    }

    /// An entry that gives no folder has no transcript a turn would find,
    /// whatever lies about in the config dir.
    #[test]
    fn a_session_without_a_folder_has_no_transcript() {
        let config = tempfile::tempdir().unwrap();
        let projects = config.path().join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        // A file of its id straight under `projects`, and a project index
        // that names no folder.
        std::fs::write(projects.join(format!("{BUSY}.jsonl")), "{}\n").unwrap();
        let unnamed = projects.join("unnamed");
        std::fs::create_dir_all(&unnamed).unwrap();
        std::fs::write(unnamed.join("sessions-index.json"), "{}").unwrap();
        std::fs::write(unnamed.join(format!("{BUSY}.jsonl")), "{}\n").unwrap();

        assert_eq!(transcript_in(config.path(), BUSY, ""), None);
    }

    #[test]
    fn invalid_json_is_unknown() {
        let s = no_spares();
        assert!(parse_agents_json(b"oops", None, &s).is_none());
        assert!(parse_agents_json(b"", None, &s).is_none());
        assert!(parse_agents_json(br#"{"error":"not signed in"}"#, None, &s).is_none());
        // An empty listing is known: nothing is open.
        assert_eq!(parse_agents_json(b"[]", None, &s), Some(Vec::new()));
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
        let s = no_spares();
        let listing = r#"[
            {"id":"aaaaaaaa","cwd":"/a","kind":"background","sessionId":"asks","state":"blocked","waitingFor":"permission"},
            {"id":"bbbbbbbb","cwd":"/a","kind":"background","sessionId":"rests","state":"blocked","waitingFor":null}
        ]"#;
        let got = parse_agents_json(listing.as_bytes(), None, &s).expect("a listing");
        assert_eq!(got[0].state, ExternalState::NeedsYou);
        assert_eq!(got[1].state, ExternalState::Idle);
    }

    #[test]
    fn the_roster_names_the_spare_workers() {
        let config = tempfile::tempdir().unwrap();
        let spare = "cccccccc-0000-0000-0000-000000000000";
        let fresh = "dddddddd-0000-0000-0000-000000000000";
        write_roster(
            config.path(),
            &format!(
                r#"{{"proto":1,"workers":{{
                "w1":{{"sessionId":"{BG}","dispatch":{{"source":"slash","launch":{{"mode":"resume","sessionId":"/home/u/.claude/projects/-home-u-p/{ORIGIN}.jsonl"}}}}}},
                "w2":{{"sessionId":"{spare}","dispatch":{{"source":"spare"}}}},
                "w3":{{"sessionId":"{fresh}","dispatch":{{"source":"cli","launch":{{"mode":"new"}}}}}}
            }}}}"#
            ),
        );
        assert_eq!(
            spare_session_ids(config.path()),
            HashSet::from([spare.to_string()])
        );

        // A config dir without a roster, or with one that can't be read:
        // nothing is a spare.
        let bare = tempfile::tempdir().unwrap();
        assert!(spare_session_ids(bare.path()).is_empty());
        write_roster(bare.path(), "not json");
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

    /// R42: the transcript is looked for only where a turn of Fleetify's
    /// would look for it, the project folder of the session's `cwd`. Claude
    /// Code may keep it elsewhere (a conversation resumed from another
    /// worktree stays where it was started), and a row made from such a
    /// file could mirror it and never continue it.
    #[test]
    fn transcript_in_looks_only_in_the_project_folder_of_the_sessions_cwd() {
        let config = tempfile::tempdir().unwrap();
        let path = write_transcript(config.path(), "/home/u/started-here", BUSY, &["{}"]);

        assert_eq!(transcript_in(config.path(), BUSY, "/home/u/p"), None);
        // It is found from the folder that holds it.
        assert_eq!(
            transcript_in(config.path(), BUSY, "/home/u/started-here"),
            Some(path)
        );
    }

    /// A session stays in the listing whether or not its transcript is
    /// found: it is open either way, and the rows and the guard go by that.
    #[test]
    fn a_listing_keeps_every_session_and_gives_each_the_transcript_it_has() {
        let config = tempfile::tempdir().unwrap();
        let background = write_transcript(config.path(), "/home/u/p", BG, &["{}"]);
        // Filed under another folder than the one the session runs in:
        // listed, but not with a transcript a turn could resume from there.
        write_transcript(config.path(), "/home/u/started-here", BUSY, &["{}"]);
        // The idle session has no message yet, so no transcript.

        let got = listing_from(
            AGENTS.as_bytes(),
            Some("system"),
            config.path(),
            spawned::since_now(),
        )
        .expect("a listing");
        let found: Vec<(&str, Option<&Path>)> = got
            .iter()
            .map(|l| (l.upstream_id.as_str(), l.transcript.as_deref()))
            .collect();
        assert_eq!(
            found,
            [(BG, Some(background.as_path())), (BUSY, None), (IDLE, None)]
        );
        assert!(got
            .iter()
            .all(|l| l.account_id.as_deref() == Some("system")));

        // Unreadable output stays unknown; it is not an empty listing.
        assert!(
            listing_from(b"oops", Some("system"), config.path(), spawned::since_now()).is_none()
        );
    }

    /// R39: a session sent to the background writes a transcript of its
    /// own, under its own id. The roster still names the conversation it
    /// was detached from, and that one is not what is running.
    #[test]
    fn a_background_session_is_its_own_conversation() {
        let config = tempfile::tempdir().unwrap();
        write_roster(
            config.path(),
            &format!(
                r#"{{"workers":{{"w1":{{"sessionId":"{BG}","dispatch":{{"source":"slash","launch":{{"mode":"resume","sessionId":"/home/u/.claude/projects/-home-u-p/{ORIGIN}.jsonl"}}}}}}}}}}"#
            ),
        );
        write_transcript(config.path(), "/home/u/p", ORIGIN, &["{}"]);
        let own = write_transcript(config.path(), "/home/u/p", BG, &["{}"]);

        let got = listing_from(
            AGENTS.as_bytes(),
            Some("system"),
            config.path(),
            spawned::since_now(),
        )
        .expect("a listing");

        let background = &got[0];
        assert_eq!(background.where_, ExternalWhere::Background);
        assert_eq!(background.upstream_id, BG);
        assert_eq!(background.short_id.as_deref(), Some("8e1d2c3b"));
        assert_eq!(background.transcript.as_deref(), Some(own.as_path()));
        assert!(got.iter().all(|l| l.upstream_id != ORIGIN), "{got:?}");
    }

    /// R43: Claude Code lists a `claude -p` like a session in a terminal
    /// for as long as it runs, and that is how Fleetify runs its own turns
    /// and helper runs. An entry whose process Fleetify started is no
    /// session of the user's: it is left out before anything reads the
    /// listing. Here, the entry as it was listed during a turn on 2.1.332.
    #[test]
    fn a_listing_leaves_out_the_claude_processes_fleetify_started() {
        // Pids no process has, so registering them hides nothing real.
        let (own, theirs): (u32, u32) = (4_100_000_101, 4_100_000_102);
        let config = tempfile::tempdir().unwrap();
        let agents = format!(
            r#"[
 {{"pid":{own},"cwd":"/home/u/p","kind":"interactive","startedAt":1795945521988,"sessionId":"{BUSY}","name":"scratch-proj-f9","status":"busy"}},
 {{"pid":{theirs},"cwd":"/home/u/p","kind":"interactive","startedAt":1795800000000,"sessionId":"{IDLE}","name":"demo-app-fd","status":"idle"}},
 {{"id":"8e1d2c3b","cwd":"/home/u/p","kind":"background","startedAt":1795008983777,"sessionId":"{BG}","state":"blocked"}}]"#
        );
        // A listing that starts now.
        let listed = || -> Vec<String> {
            listing_from(
                agents.as_bytes(),
                Some("system"),
                config.path(),
                spawned::since_now(),
            )
            .expect("a listing")
            .into_iter()
            .map(|session| session.upstream_id)
            .collect()
        };

        let turn = spawned::SpawnedPid::register(Some(own));
        // The terminal session keeps its place: its pid is not Fleetify's.
        // So does the background one, which has no pid.
        assert_eq!(listed(), [IDLE, BG]);

        // Once the turn's process has exited, an entry with that pid in a
        // listing started since is whatever the listing says it is.
        drop(turn);
        assert_eq!(listed(), [BUSY, IDLE, BG]);
    }

    /// R46: `claude agents` reads what is open while a turn's CLI still
    /// runs, and the turn ends (its CLI reaped, the registration dropped)
    /// before Fleetify reads the output. The entry is Fleetify's all the
    /// same: its process was registered while the listing ran. Kept, it
    /// would mark the turn's own row as open in a terminal, and tie it to
    /// one for good.
    #[test]
    fn a_turn_that_ends_while_the_listing_runs_is_left_out_all_the_same() {
        // Pids no process has, so registering them hides nothing real.
        let (own, theirs): (u32, u32) = (4_100_000_103, 4_100_000_104);
        let config = tempfile::tempdir().unwrap();
        let agents = format!(
            r#"[
 {{"pid":{own},"cwd":"/home/u/p","kind":"interactive","startedAt":1795945521988,"sessionId":"{BUSY}","name":"scratch-proj-f9","status":"busy"}},
 {{"pid":{theirs},"cwd":"/home/u/p","kind":"interactive","startedAt":1795800000000,"sessionId":"{IDLE}","name":"demo-app-fd","status":"idle"}}]"#
        );
        let parsed = |output: &[u8], since| -> Vec<String> {
            listing_from(output, Some("system"), config.path(), since)
                .expect("a listing")
                .into_iter()
                .map(|session| session.upstream_id)
                .collect()
        };

        // The turn runs as the listing starts, and is over by the time the
        // output is read.
        let turn = spawned::SpawnedPid::register(Some(own));
        let listing = spawned::since_now();
        let output = agents.clone().into_bytes();
        drop(turn);
        assert_eq!(parsed(&output, listing), [IDLE]);

        // A turn that starts and ends while the listing runs.
        let listing = spawned::since_now();
        drop(spawned::SpawnedPid::register(Some(own)));
        assert_eq!(parsed(agents.as_bytes(), listing), [IDLE]);

        // A listing that starts once the turn is over lists what it lists:
        // by then the pid may be another process's.
        assert_eq!(
            parsed(agents.as_bytes(), spawned::since_now()),
            [BUSY, IDLE]
        );
    }

    /// R46: the registry remembers a released pid for longer than a
    /// listing can run before it counts as unknown, with the listing
    /// loop's interval on top.
    #[test]
    fn a_released_pid_is_remembered_for_longer_than_a_listing_and_a_poll_interval() {
        let poll = Duration::from_millis(super::super::poller::poll_interval_ms(None));
        assert!(
            spawned::REMEMBERED_FOR >= LIST_TIMEOUT + poll,
            "{:?} < {LIST_TIMEOUT:?} + {poll:?}",
            spawned::REMEMBERED_FOR
        );
    }

    /// R47, L-5: the `claude` a listing starts inherits nothing that says
    /// it runs inside a Claude Code session, like every other `claude`
    /// Fleetify starts, and gets the account's own variables. Only its
    /// output is read: what it writes to stderr goes nowhere, not into
    /// memory. Against a stand-in `claude` on PATH that records the names
    /// of its variables and where its stderr goes.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn the_listings_claude_inherits_no_session_env_and_its_stderr_goes_nowhere() {
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let restore = crate::test_support::RestoreEnv::saving(&spawned::SESSION_ENV);
        // What a Claude Code session started from a terminal sets.
        std::env::set_var("CLAUDE_CODE_ENTRYPOINT", "cli");
        std::env::set_var("CLAUDECODE", "1");
        let cli = crate::test_support::StandInClaude::new("[]\n");
        let path = cli.on_path();
        let account = [(
            "CLAUDE_CONFIG_DIR".to_string(),
            "/home/u/.claude-work".to_string(),
        )];

        let release = async {
            cli.pid().await;
            cli.release();
        };
        let (output, ()) = tokio::join!(agents_json(&account), release);
        drop(path);
        drop(restore);

        assert_eq!(output.as_deref(), Ok(&b"[]\n"[..]));
        let names = cli.env_names();
        assert!(
            names.iter().any(|name| name == "CLAUDE_CONFIG_DIR"),
            "the account's variable is passed on: {names:?}"
        );
        for var in spawned::SESSION_ENV {
            assert!(
                !names.iter().any(|name| name == var),
                "the listing's claude inherited {var}"
            );
        }
        if cfg!(target_os = "linux") {
            assert_eq!(cli.stderr_target().as_deref(), Some("/dev/null"));
        }
    }

    #[test]
    fn only_a_config_dir_with_a_projects_folder_can_hold_sessions() {
        let config = tempfile::tempdir().unwrap();
        // A `~/.claude-<name>` folder that is no account, or one never used.
        assert_eq!(has_projects(config.path()), Ok(false));
        assert_eq!(has_projects(&config.path().join("missing")), Ok(false));

        std::fs::write(config.path().join("projects"), "").unwrap();
        assert_eq!(has_projects(config.path()), Ok(false));

        std::fs::remove_file(config.path().join("projects")).unwrap();
        std::fs::create_dir(config.path().join("projects")).unwrap();
        assert_eq!(has_projects(config.path()), Ok(true));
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

    /// A session sent to the background goes on in a transcript that starts
    /// with the summary of what came before. That is the CLI's text, not a
    /// prompt: the title is the first thing the user typed after it.
    #[test]
    fn a_transcript_that_starts_at_a_compaction_summary_is_titled_by_its_first_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(
            &path,
            [
                r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation that ran out of context."}}"#,
                r#"{"type":"user","isMeta":true,"message":{"content":[{"type":"text","text":"The user opened src/main.rs in the IDE."}]}}"#,
                r#"{"type":"user","message":{"content":"now fix the login page"}}"#,
            ]
            .join("\n"),
        )
        .unwrap();

        assert_eq!(
            title_for(Some(&path), Some("demo-app-07"), "/home/u/p"),
            "now fix the login page"
        );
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

    /// L-3: when the accounts added in Fleetify can't be read, the round
    /// says so with a listing that speaks for no account in particular and
    /// is unknown. Read as an account list that is complete, it would let
    /// every listing count as succeeded: the rows of those accounts, and the
    /// rows that follow the main account, would close while a terminal may
    /// have them open. The System account's own listing still counts.
    // The lock serialises changes to the environment against the other
    // tests; the awaited database calls never contend on it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn accounts_that_cannot_be_read_leave_their_rows_unknown_not_closed() {
        let home = tempfile::tempdir().unwrap();
        let _pin = crate::test_support::PinnedHome::new(home.path());
        // No transcript is under the System config dir, so its listing is
        // known, and starts no `claude`.
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        for (id, account) in [
            ("managed", Some("acc-0123")),
            ("follows-main", None),
            ("system-row", Some("system")),
        ] {
            sqlx::query(
                "INSERT INTO sessions (id,title,tool,command,created_at,origin,\
                 claude_session_id,account_id,external_where,external_state,external_seen_at) \
                 VALUES (?,?,'claude-code','claude-code','2026-11-27T09:00:00Z','cli',\
                 ?,?,'terminal','idle','2026-11-27T09:59:55+00:00')",
            )
            .bind(id)
            .bind(id)
            .bind(format!("conversation-of-{id}"))
            .bind(account)
            .execute(&pool)
            .await
            .expect("insert session row");
        }
        sqlx::query("ALTER TABLE accounts RENAME TO accounts_away")
            .execute(&pool)
            .await
            .unwrap();

        let listings = list_live(&pool).await;

        assert_eq!(listings.len(), 2, "the System account's, and one more");
        assert_eq!(listings[0].sessions, Ok(Vec::new()), "System's is known");
        let unread = &listings[1];
        assert_eq!(unread.account_id, None);
        let Err(why) = &unread.sessions else {
            panic!("it is unknown, not empty");
        };
        assert!(
            why.starts_with("could not read the Claude accounts"),
            "it says why"
        );

        let now: chrono::DateTime<chrono::Utc> = "2026-11-27T10:00:00Z".parse().unwrap();
        let sm = crate::session_manager::SessionManager::for_tests();
        let cfg = crate::config::AppConfig::load(None).expect("the built-in config");
        let failures = super::super::reconcile::Failures::default();
        super::super::reconcile::reconcile(
            &pool,
            &sm,
            &cfg,
            &listings,
            &HashSet::new(),
            &failures,
            now,
        )
        .await
        .expect("the tick succeeds");
        let open_elsewhere = |id: &'static str| {
            let pool = &pool;
            async move {
                sqlx::query_scalar::<_, Option<String>>(
                    "SELECT external_where FROM sessions WHERE id = ?",
                )
                .bind(id)
                .fetch_one(pool)
                .await
                .expect("the row exists")
            }
        };
        assert_eq!(
            open_elsewhere("managed").await.as_deref(),
            Some("terminal"),
            "a row of an account added in Fleetify stays as it was"
        );
        assert_eq!(
            open_elsewhere("follows-main").await.as_deref(),
            Some("terminal"),
            "a row that follows the main account stays as it was"
        );
        assert_eq!(
            open_elsewhere("system-row").await,
            None,
            "the System account's own listing closes its row"
        );
    }

    /// L-11: the System account is where a `claude` started with no
    /// account of its own keeps its sessions: `$CLAUDE_CONFIG_DIR` when
    /// Fleetify's environment sets it, which that `claude` inherits, and
    /// `~/.claude` otherwise. Its listing, roster and transcripts are read
    /// there.
    // The lock serialises changes to the environment against the other
    // tests; the awaited database calls never contend on it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn the_system_account_is_where_claude_config_dir_points() {
        let home = tempfile::tempdir().unwrap();
        let _pin = crate::test_support::PinnedHome::new(home.path());
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let system_dir = |accounts: &[ClaudeAccount]| {
            let (id, dir, env) = accounts.first().cloned().expect("System comes first");
            assert_eq!(id.as_deref(), Some("system"));
            assert!(env.is_empty(), "System runs with no variable of its own");
            dir
        };

        let (unset, _) = claude_accounts(&pool).await;
        assert_eq!(system_dir(&unset), home.path().join(".claude"));

        let elsewhere = home.path().join("configs").join("work");
        std::env::set_var("CLAUDE_CONFIG_DIR", &elsewhere);
        let (set, _) = claude_accounts(&pool).await;
        assert_eq!(system_dir(&set), elsewhere);

        // Set to nothing is not set.
        std::env::set_var("CLAUDE_CONFIG_DIR", "");
        let (empty, _) = claude_accounts(&pool).await;
        assert_eq!(system_dir(&empty), home.path().join(".claude"));
    }

    /// L-11: when `$CLAUDE_CONFIG_DIR` points at one of the
    /// `~/.claude-<name>` dirs, however it spells it, the System account
    /// is that dir's account. It is listed once, under the id of its own
    /// (`dir:.claude-<name>`), which a turn resumes under whatever the
    /// environment says at the next start: System follows the variable,
    /// and a row listed under it would resume in `~/.claude` once the
    /// variable is gone.
    // The lock serialises changes to the environment against the other
    // tests; the awaited database calls never contend on it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_config_dir_the_variable_points_at_is_listed_once_under_its_own_id() {
        let home = tempfile::tempdir().unwrap();
        let _pin = crate::test_support::PinnedHome::new(home.path());
        for dir in [".claude-2", ".claude-work"] {
            std::fs::create_dir_all(home.path().join(dir)).unwrap();
        }
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let work = home.path().join(".claude-work");
        std::env::set_var(
            "CLAUDE_CONFIG_DIR",
            home.path()
                .join(".claude-2")
                .join("..")
                .join(".claude-work"),
        );

        let (got, unread) = claude_accounts(&pool).await;

        assert_eq!(unread, None);
        let config_dir = |dir: &Path| {
            vec![(
                "CLAUDE_CONFIG_DIR".to_string(),
                dir.to_string_lossy().into_owned(),
            )]
        };
        let two = home.path().join(".claude-2");
        assert_eq!(
            got,
            vec![
                (
                    Some("dir:.claude-2".to_string()),
                    two.clone(),
                    config_dir(&two)
                ),
                (
                    Some("dir:.claude-work".to_string()),
                    work.clone(),
                    config_dir(&work)
                ),
            ]
        );
    }

    // The lock serialises changes to the environment against the other
    // tests; the awaited database calls never contend on it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn claude_accounts_lists_system_discovered_and_managed_accounts() {
        let home = tempfile::tempdir().unwrap();
        let _pin = crate::test_support::PinnedHome::new(home.path());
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
        let (got, unread) = claude_accounts(&pool).await;
        assert_eq!(unread, None, "every account could be read");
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
        for (n, (id, _, env)) in got.iter().enumerate() {
            assert_eq!(
                &accounts::resolve_env(&pool, "claude-code", id.as_deref(), "u1").await,
                env,
                "entry {n} of the list above"
            );
        }
    }
}
