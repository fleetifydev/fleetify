//! A turn on a server (spec §9.3, §9.4): the check before it, the refusal
//! that says how to fix what's missing, and the rewrite of what the agent's
//! stream says about a sign-in or a dropped connection.
//!
//! [`prepare`] runs before the turn's bridge is built, on window and
//! dispatched turns alike. It connects, checks the server in one round
//! trip (`sh -s`, or PowerShell on Windows; a success is kept 60 s), and
//! on Windows names what's missing there first (Full Language mode,
//! PowerShell 5.1, a program it can start, Git for Windows for Claude
//! Code). It settles the API key the agent gets
//! and the reverse forward, caps the session's mode by the server's
//! policy, and registers the turn's [`RunContext`]. The bridge then gets
//! the `sshrun://` marker as its folder. Each failure is one refusal, sent
//! as a `remote_refusal` frame with the buttons that fix it; a server
//! session never falls back to running here.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::sync::broadcast::error::RecvError;

use crate::bridges::BridgeEvent;
use crate::models::session::Session;
use crate::services::container::credentials::tier_a_key;
use crate::services::exec_target::{run_marker, ExecTarget, SSH_UNTIED};
use crate::services::remote::errors::{user_message, ErrorKind, RemoteError};
use crate::services::remote::model::RemoteConnection;
use crate::services::remote::probe::{Platform, TurnCheck, WindowsProbe};
use crate::services::remote::profiles::{self, RemoteProfile, RemoteSupport};
use crate::services::remote::run::{self, RunContext, RunTurnGuard, WinRun, NOT_READY};
use crate::services::remote::state::ConnState;
use crate::services::remote::{attachments, policy, store, tunnel, Lease, RemoteManager};
use crate::services::turn_scope::TurnScope;

/// How long a server check that passed is reused.
const CHECK_TTL: Duration = Duration::from_secs(60);

/// The refusal reason of a turn stopped while it got ready: no card, the
/// turn just ends.
pub(crate) const STOPPED: &str = "stopped";

const SERVER_MISSING: &str =
    "This session's server was removed. Pick a server or a local folder from the source menu.";
const KEY_LINE: &str = " Or turn on \"Send my API keys to this server\" in Settings → Remote.";

/// A turn that runs on a server, ready to start: the marker its bridge
/// runs in, and the guard that keeps its context (and stops its agents
/// when dropped). Hold it to the end of the turn.
pub(crate) struct RemoteTurn {
    pub marker: String,
    /// Held for its drop alone.
    pub _guard: RunTurnGuard,
}

/// Why a turn on a server can't start, and how to fix it: `actions` are
/// the card's buttons (`pick_folder`, `server_sign_in`, `settings`,
/// `terminal`, `install`, `check_again`, `sign_in`).
pub(crate) struct RemoteRefusal {
    pub reason: &'static str,
    pub message: String,
    pub actions: Vec<&'static str>,
    pub connection_id: String,
    pub server: String,
    pub provider_id: Option<String>,
}

/// Gets `session`'s turn on its server ready ([`RemoteTurn`]); `Ok(None)`
/// when the session doesn't run on a server. `interactive`: the user is at
/// the window, so a sign-in ssh asks for is put to them and waited for; a
/// dispatched turn is refused with `needs_you` instead. A halt of `scope`
/// (Stop, Interrupt) while it waits ends it with [`STOPPED`]. Caps the
/// row's mode and sandbox in memory by the server's policy.
pub(crate) async fn prepare(
    pool: &SqlitePool,
    mgr: &Arc<RemoteManager>,
    session: &mut Session,
    interactive: bool,
    scope: Option<TurnScope>,
) -> Result<Option<RemoteTurn>, Box<RemoteRefusal>> {
    if !session.runs_on_server() {
        return Ok(None);
    }
    let mut refusal = RemoteRefusal {
        reason: "",
        message: String::new(),
        actions: Vec::new(),
        connection_id: session.remote_connection_id.clone().unwrap_or_default(),
        server: String::new(),
        provider_id: profiles::profile_for(&session.tool).map(|p| p.provider_id.to_string()),
    };
    let refuse = |mut r: RemoteRefusal,
                  reason: &'static str,
                  message: String,
                  actions: &[&'static str]|
     -> Result<Option<RemoteTurn>, Box<RemoteRefusal>> {
        r.reason = reason;
        r.message = message;
        r.actions = actions.to_vec();
        // Boxed: the refusal is large, and only the refused path carries it.
        Err(Box::new(r))
    };

    // 1. The server.
    let ExecTarget::Ssh {
        connection_id,
        workdir,
    } = session.exec_target()
    else {
        return refuse(
            refusal,
            "server_missing",
            SSH_UNTIED.into(),
            &["pick_folder"],
        );
    };
    let conn = match store::get(pool, session.user_id.as_deref(), &connection_id).await {
        Ok(Some(conn)) => conn,
        Ok(None) => {
            return refuse(
                refusal,
                "server_missing",
                SERVER_MISSING.into(),
                &["pick_folder"],
            )
        }
        Err(e) => {
            tracing::warn!(session_id = %session.id, "remote: the session's server is unreadable: {e}");
            return refuse(refusal, "not_ready", NOT_READY.into(), &["check_again"]);
        }
    };
    refusal.server = conn.name.clone();

    // 2. The agent.
    if let Err(message) = profiles::check_tool(&session.tool) {
        return refuse(refusal, "agent_unsupported", message, &[]);
    }
    let profile =
        profiles::profile_for(&session.tool).filter(|p| p.support == RemoteSupport::Supported);
    let cli = profile.map(|p| p.provider_id);
    // A read-only server runs only the agents known to stay read only.
    if conn.policy == crate::services::remote::model::Policy::ReadOnly
        && !policy::stays_read_only(&session.tool)
    {
        let message =
            policy::read_only_unverified(&profiles::agent_label(&session.tool), &conn.name);
        return refuse(refusal, "read_only_unverified", message, &["settings"]);
    }

    // 3. The connection.
    let lease = match lease_for(mgr, &conn, interactive, scope.as_ref()).await {
        Ok(lease) => lease,
        Err(Leasing::Stopped) => return refuse(refusal, STOPPED, String::new(), &[]),
        Err(Leasing::NeedsYou) => {
            let message = format!("{} needs you to sign in to the server.", conn.name);
            return refuse(refusal, "needs_you", message, &["server_sign_in"]);
        }
        Err(Leasing::Failed(e)) => {
            return refuse(refusal, "connection", e.to_string(), &["settings"]);
        }
    };

    // 4. What a dropped connection left running there.
    if unless_halted(scope.as_ref(), run::finish_pending_kills(mgr, &lease))
        .await
        .is_none()
    {
        return refuse(refusal, STOPPED, String::new(), &[]);
    }

    // 5. The check.
    let key = (conn.id.clone(), cli.map(str::to_string), workdir.clone());
    let check = match cached_check(&key) {
        Some(check) => check,
        None => match unless_halted(scope.as_ref(), mgr.check(&lease, cli, &workdir)).await {
            None => return refuse(refusal, STOPPED, String::new(), &[]),
            Some(Err(e)) => return refuse(refusal, "connection", e.to_string(), &["settings"]),
            Some(Ok(check)) => check,
        },
    };
    let windows: Option<&WindowsProbe> = match check.platform {
        Platform::Posix => None,
        Platform::Windows => match check.windows.as_ref() {
            Some(windows) => Some(windows),
            // Windows, but nothing it could read: refused, as below.
            None => {
                let message = user_message(ErrorKind::Other, &lease.dest_label());
                return refuse(refusal, "connection", message, &["settings"]);
            }
        },
        // It printed nothing: broken is refused, never guessed at.
        Platform::Unknown => {
            let message = user_message(ErrorKind::Other, &lease.dest_label());
            return refuse(refusal, "connection", message, &["settings"]);
        }
    };
    if let Some(windows) = windows {
        if !windows.full_language {
            let message = format!(
                "PowerShell on {} runs in Constrained Language mode, so Fleetify can't run \
                 anything there. Ask the server's admin to allow Full Language mode for your \
                 account.",
                conn.name
            );
            return refuse(refusal, "powershell_locked", message, &["settings"]);
        }
        if !powershell_5_1(&windows.ps_version) {
            let message = format!(
                "Fleetify needs Windows PowerShell 5.1 or later on {}.",
                conn.name
            );
            return refuse(refusal, "powershell_old", message, &["settings"]);
        }
    }
    if check.login_noise {
        let message = if windows.is_some() {
            format!(
                "Your PowerShell profile on {0} prints text before every command, which breaks \
                 agents. Remove that output from your profile on {0} (the file $PROFILE names).",
                conn.name
            )
        } else {
            format!(
                "Your login shell on {0} prints text before every command, which breaks agents. \
                 Remove that output from your shell startup files on {0}, such as ~/.bashrc.",
                conn.name
            )
        };
        return refuse(refusal, "noisy_shell", message, &["terminal"]);
    }
    let found = check.agent.clone();
    let binary = found
        .as_ref()
        .and_then(|a| a.path.clone())
        .filter(|p| !p.is_empty());
    if let Some(profile) = profile {
        // The install terminal's command for this server's kind.
        let installs = match windows {
            Some(_) => profile.install_windows().is_some(),
            None => profile.install_posix().is_some(),
        };
        let reinstall: &[&'static str] = if installs {
            &["install", "check_again"]
        } else {
            &["check_again"]
        };
        if binary.is_none() {
            let message = format!("{} isn't installed on {}.", profile.label, conn.name);
            return refuse(refusal, "not_installed", message, reinstall);
        }
        if let Some(windows) = windows {
            let startable = windows
                .launch
                .iter()
                .any(|l| l.provider_id == profile.provider_id);
            if !startable {
                let message = format!(
                    "Fleetify can't start {} on {}: it isn't installed as a program Fleetify \
                     knows how to start. Reinstall it with its Windows installer or with npm.",
                    profile.label, conn.name
                );
                return refuse(refusal, "not_startable", message, reinstall);
            }
            if profile.needs_git_bash && windows.git_bash.is_none() {
                let message = format!(
                    "{} on Windows needs Git for Windows. Install it on {}, then check again.",
                    profile.label, conn.name
                );
                return refuse(
                    refusal,
                    "needs_git_bash",
                    message,
                    &["terminal", "check_again"],
                );
            }
        }
    }
    if check.workdir_exists == Some(false) {
        let message = format!("The folder {workdir} isn't on {}.", conn.name);
        return refuse(refusal, "no_folder", message, &["pick_folder"]);
    }

    // 6. The credential (§9.4): the CLI's own sign-in there, else the key
    //    from here when the server takes it. Unknown runs; a sign-in the
    //    agent asks for mid-turn is rewritten ([`rewrite`]).
    let mut forwarded_env = Vec::new();
    if let Some(profile) = profile {
        let signed_in = found.as_ref().and_then(|a| a.signed_in);
        if signed_in != Some(true) {
            let key_here = tier_a_key(profile.provider_id);
            let has_key = key_here.is_some();
            match key_here {
                Some(pair) if conn.forward_api_keys => forwarded_env.push(pair),
                _ if signed_in == Some(false) => {
                    let r = not_signed_in(profile, &conn, has_key);
                    return refuse(refusal, r.reason, r.message, &r.actions);
                }
                _ => {}
            }
        }
    }

    // 7. The mode, capped by the server's policy, on this turn's copy of
    //    the row (create, PATCH and policy changes cap the stored one).
    if let Some(mode) = policy::cap_mode(conn.policy, &session.tool, &session.permission_mode) {
        session.permission_mode = mode.to_string();
    }
    if let Some(sandbox) = policy::cap_sandbox(conn.policy, session.sandbox.as_deref()) {
        session.sandbox = sandbox.map(str::to_string);
    }

    // 8. The tunnel: Claude asks through it unless it skips approvals, and
    //    the tools of attached servers ride it. Without it, Claude in a
    //    mode that asks isn't started; anything else runs without.
    let asks = profile.is_some_and(|p| p.asks_over_tunnel);
    let needed = asks && session.permission_mode != "bypassPermissions";
    let attached = attachments::load_for_session(pool, &session.id, session.user_id.as_deref())
        .await
        .is_ok_and(|servers| !servers.is_empty());
    let mut tunnel_port = None;
    if asks || attached {
        let forward = async {
            match tunnel::port() {
                Some(port) => mgr.forward_remote(&lease, port).await,
                None => Err(RemoteError::Io("The tunnel's listener isn't up.".into())),
            }
        };
        match unless_halted(scope.as_ref(), forward).await {
            None => return refuse(refusal, STOPPED, String::new(), &[]),
            Some(Ok(port)) => tunnel_port = Some(port),
            Some(Err(_)) if needed => {
                let agent = profile.map_or("The agent", |p| p.label);
                let message = format!(
                    "{} doesn't allow port forwarding, so {agent} can't ask you before it acts. \
                     Allow TCP forwarding on the server, or set its commands to Full in \
                     Settings → Remote.",
                    conn.name
                );
                return refuse(refusal, "no_tunnel", message, &["settings"]);
            }
            Some(Err(e)) => {
                tracing::debug!(
                    session_id = %session.id,
                    error = ?e.kind(),
                    "remote: running without the tunnel"
                );
            }
        }
    }

    // A check that let the turn start is kept for the next ones.
    keep_check(key, &check);

    // 9. The turn's context, which the bridge starts the agent through.
    let marker = run_marker(&conn.id, &workdir);
    let windows = check.windows.map(|w| WinRun {
        login: w.login,
        launch: profile.and_then(|p| {
            w.launch
                .into_iter()
                .find(|l| l.provider_id == p.provider_id)
        }),
        git_bash: w.git_bash,
    });
    let guard = run::register(
        RunContext {
            session_id: session.id.clone(),
            connection: conn,
            workdir,
            home: check.home,
            path: check.path,
            profile,
            binary,
            tunnel_port,
            forwarded_env,
            lease,
            windows,
        },
        scope,
    );
    Ok(Some(RemoteTurn {
        marker,
        _guard: guard,
    }))
}

/// Whether `version` (`$PSVersionTable.PSVersion`, `5.1.19041.4648`) is
/// Windows PowerShell 5.1 or later. One it can't read isn't.
fn powershell_5_1(version: &str) -> bool {
    let mut parts = version.trim().split('.').map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (5, 1),
        (Some(Ok(major)), None) => major > 5,
        _ => false,
    }
}

/// The refusal of a server turn whose context went missing: the bridge's
/// backstop copy.
pub(crate) fn not_ready_refusal(session: &Session) -> RemoteRefusal {
    RemoteRefusal {
        reason: "not_ready",
        message: NOT_READY.into(),
        actions: vec!["check_again"],
        connection_id: session.remote_connection_id.clone().unwrap_or_default(),
        server: String::new(),
        provider_id: profiles::profile_for(&session.tool).map(|p| p.provider_id.to_string()),
    }
}

/// The `remote_refusal` frame of `r` for session `session_id`.
pub(crate) fn refusal_frame(session_id: &str, r: &RemoteRefusal) -> Value {
    json!({
        "type": "remote_refusal",
        "session_id": session_id,
        "reason": r.reason,
        "message": r.message,
        "actions": r.actions,
        "connection_id": r.connection_id,
        "server": r.server,
        "provider_id": r.provider_id,
    })
}

/// What session `session_id`'s turn on a server shows in place of `ev`,
/// when it differs: a sign-in the agent asks for is the server's sign-in
/// card, not this machine's, and an error while the connection is down is
/// the lost-connection line, not ssh's words. None when the session has no
/// turn on a server.
pub(crate) async fn rewrite(session_id: &str, ev: &BridgeEvent) -> Option<Value> {
    let ctx = run::current(session_id)?;
    match ev {
        BridgeEvent::LoginRequired { .. } => {
            let profile = ctx.profile?;
            // The check that said it could run no longer holds.
            forget_checks(&ctx.connection.id);
            let has_key = tier_a_key(profile.provider_id).is_some();
            let r = not_signed_in(profile, &ctx.connection, has_key);
            Some(refusal_frame(session_id, &r))
        }
        BridgeEvent::Error { .. } => {
            let message = lost_connection(&ctx).await?;
            Some(json!({ "type": "error", "session_id": session_id, "error": message }))
        }
        _ => None,
    }
}

/// The lost-connection line for session `session_id`'s turn on a server,
/// when its connection is down; None otherwise.
pub(crate) async fn lost_connection_message(session_id: &str) -> Option<String> {
    let ctx = run::current(session_id)?;
    lost_connection(&ctx).await
}

async fn lost_connection(ctx: &RunContext) -> Option<String> {
    let mgr = RemoteManager::global()?;
    if matches!(
        mgr.state(&ctx.connection.id).await,
        ConnState::Connected { .. }
    ) {
        return None;
    }
    Some(format!(
        "Lost connection to {}. Send your message again once it's back: the agent picks up the \
         conversation where it left off.",
        ctx.connection.name
    ))
}

/// The `not_signed_in` refusal of `profile` on `conn`. `has_key`: a key for
/// it exists here, which the server would get with forwarding on.
fn not_signed_in(profile: &RemoteProfile, conn: &RemoteConnection, has_key: bool) -> RemoteRefusal {
    let mut message = format!("{} isn't signed in on {}.", profile.label, conn.name);
    let mut actions = vec!["sign_in", "check_again"];
    if has_key && !conn.forward_api_keys {
        message.push_str(KEY_LINE);
        actions.push("settings");
    }
    RemoteRefusal {
        reason: "not_signed_in",
        message,
        actions,
        connection_id: conn.id.clone(),
        server: conn.name.clone(),
        provider_id: Some(profile.provider_id.to_string()),
    }
}

/// Why a lease couldn't be had.
enum Leasing {
    Stopped,
    NeedsYou,
    Failed(RemoteError),
}

/// A lease on `conn`. A non-interactive one doesn't wait for the user: once
/// ssh asks them something, it gives up with `NeedsYou` (the question stays
/// open in Settings). A halt of `scope` gives up with `Stopped`.
async fn lease_for(
    mgr: &Arc<RemoteManager>,
    conn: &RemoteConnection,
    interactive: bool,
    scope: Option<&TurnScope>,
) -> Result<Lease, Leasing> {
    // Subscribed first, so no change of state goes unseen.
    let mut events = mgr.subscribe();
    let leasing = mgr.lease(conn, interactive);
    tokio::pin!(leasing);
    let halted = halted(scope);
    tokio::pin!(halted);
    loop {
        if !interactive && matches!(mgr.state(&conn.id).await, ConnState::NeedsYou { .. }) {
            return Err(Leasing::NeedsYou);
        }
        tokio::select! {
            leased = &mut leasing => return leased.map_err(Leasing::Failed),
            () = &mut halted => return Err(Leasing::Stopped),
            event = events.recv() => {
                if matches!(event, Err(RecvError::Closed)) {
                    return leasing.await.map_err(Leasing::Failed);
                }
            }
        }
    }
}

/// Resolves once `scope` halts; never without one.
async fn halted(scope: Option<&TurnScope>) {
    match scope {
        Some(scope) => scope.halted().await,
        None => std::future::pending().await,
    }
}

/// `fut`'s output, or None when `scope` halts first.
async fn unless_halted<T>(scope: Option<&TurnScope>, fut: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        out = fut => Some(out),
        () = halted(scope) => None,
    }
}

/// (connection id, CLI provider id, folder) → a check that let a turn
/// start, and when it was made.
type CheckKey = (String, Option<String>, String);

fn checks() -> MutexGuard<'static, HashMap<CheckKey, (Instant, TurnCheck)>> {
    static MAP: OnceLock<Mutex<HashMap<CheckKey, (Instant, TurnCheck)>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn cached_check(key: &CheckKey) -> Option<TurnCheck> {
    checks()
        .get(key)
        .filter(|(at, _)| at.elapsed() < CHECK_TTL)
        .map(|(_, check)| check.clone())
}

fn keep_check(key: CheckKey, check: &TurnCheck) {
    let mut map = checks();
    map.retain(|_, (at, _)| at.elapsed() < CHECK_TTL);
    map.insert(key, (Instant::now(), check.clone()));
}

fn forget_checks(connection_id: &str) {
    checks().retain(|(id, _, _), _| id != connection_id);
}
