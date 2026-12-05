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
///    when Fleetify's environment sets it
///    ([`accounts::claude_system_config_dir`]):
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
        vec![(
            accounts::CLAUDE_CONFIG_DIR.to_string(),
            dir.to_string_lossy().into_owned(),
        )]
    };

    let override_dir = accounts::config_dir_override(TOOL);
    let discovered = off_runtime(move || {
        let discovered = accounts::discovered_config_dirs(TOOL);
        // Both sides as the disk resolves them: `..`, links, a trailing `/`.
        let system_is_discovered = override_dir.is_some_and(|dir| {
            let dir = fleetify_core::canonicalize_or_keep(&dir);
            discovered
                .iter()
                .any(|(_, found)| fleetify_core::canonicalize_or_keep(found) == dir)
        });
        (discovered, system_is_discovered)
    })
    .await;

    let mut found = Vec::new();
    if !matches!(discovered, Ok((_, true))) {
        found.push((
            Some(SYSTEM_ACCOUNT_ID.to_string()),
            accounts::claude_system_config_dir(),
            Vec::new(),
        ));
    }
    let mut unread = Vec::new();
    match discovered {
        Ok((discovered, _)) => {
            for (name, dir) in discovered {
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
mod tests;
