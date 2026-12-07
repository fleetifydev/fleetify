//! GitHub as a built-in provider for MCP servers: a server whose entry says
//! `auth: {provider: "github"}` (the GitHub plugin's: GitHub's official
//! server at `api.githubcopilot.com`) gets the GitHub sign-in the app itself
//! uses, the Fleetify OAuth link or the `gh` CLI, whichever the user chose.
//!
//! The renderer keeps that choice and tells it here ([`set_method`]). The
//! shell, which owns the keychain and finds `gh`, pushes both tokens
//! ([`set_tokens_if`]) and registers how to read them again, renewing the
//! link's first when GitHub refused it ([`set_renewer`]).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::secrets::{self, McpSecret};
use super::{registry, status};

/// The provider's id in `auth: {provider}`.
pub const ID: &str = "github";
/// The only host its token is sent to.
const HOST: &str = "api.githubcopilot.com";
/// Where the chosen method is kept: a name no server can have.
const SECRET: &str = "@github";

struct Tokens {
    link: Option<String>,
    cli: Option<String>,
}

static TOKENS: RwLock<Tokens> = RwLock::new(Tokens {
    link: None,
    cli: None,
});

/// Bumped when the signed-in identity changes ([`clear`]), so a token push
/// that started before can't publish the previous identity's tokens.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Reads the tokens again and pushes them ([`set_tokens`]); `true` renews
/// the OAuth link's token first.
pub type Renewer = Arc<dyn Fn(bool) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

static RENEWER: OnceLock<Renewer> = OnceLock::new();

/// The identity a token push starts from ([`set_tokens_if`]).
pub fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// Forget both tokens (a sign-out, a new user). A push that started before
/// publishes nothing afterwards.
pub fn clear() {
    if let Ok(mut t) = TOKENS.write() {
        GENERATION.fetch_add(1, Ordering::SeqCst);
        t.link = None;
        t.cli = None;
    }
    reprobe();
}

/// Publish the OAuth link's token and the `gh` CLI's, as a push read them,
/// unless the identity changed since it started (`generation`). The check
/// and the write happen under one lock, as [`clear`]'s do. Whether they
/// were published.
pub fn set_tokens_if(generation: u64, link: Option<String>, cli: Option<String>) -> bool {
    let keep = |t: Option<String>| t.filter(|t| !t.trim().is_empty());
    let (link, cli) = (keep(link), keep(cli));
    let changed = {
        let Ok(mut t) = TOKENS.write() else {
            return false;
        };
        if GENERATION.load(Ordering::SeqCst) != generation {
            return false;
        }
        let changed = t.link != link || t.cli != cli;
        t.link = link;
        t.cli = cli;
        changed
    };
    // A server checked before the tokens arrived (or after they changed)
    // is checked again.
    if changed {
        reprobe();
    }
    true
}

/// How to read the tokens again (set once, by the shell).
pub fn set_renewer(renewer: Renewer) {
    let _ = RENEWER.set(renewer);
}

/// Whether the server `cfg` signs in through GitHub.
pub fn names(cfg: &Value) -> bool {
    cfg.pointer("/auth/provider").and_then(Value::as_str) == Some(ID)
}

/// The sign-in the user chose: `oauth` or `cli`.
pub fn method() -> Option<String> {
    secrets::get(SECRET)?
        .extra
        .get("method")?
        .as_str()
        .map(str::to_string)
}

/// Keep the user's choice (`None`: GitHub isn't connected).
pub fn set_method(method: Option<&str>) -> Result<(), String> {
    match method {
        Some(m @ ("oauth" | "cli")) => {
            let mut extra = HashMap::new();
            extra.insert("method".to_string(), json!(m));
            secrets::set(
                SECRET,
                &McpSecret {
                    extra,
                    ..Default::default()
                },
            )
        }
        None => {
            secrets::delete(SECRET);
            Ok(())
        }
        Some(other) => Err(format!("no GitHub sign-in called {other:?}")),
    }
}

/// Whether `url` is GitHub's MCP server.
pub fn serves(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .is_some_and(|u| u.scheme() == "https" && u.host_str() == Some(HOST))
}

/// The chosen sign-in's token for a request to `url`: only GitHub's MCP
/// host gets it.
pub fn token_for(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "https" || u.host_str()? != HOST {
        return None;
    }
    let method = method()?;
    let t = TOKENS.read().ok()?;
    match method.as_str() {
        "oauth" => t.link.clone(),
        "cli" => t.cli.clone(),
        _ => None,
    }
}

/// Whether the server `cfg` has a GitHub token to send.
pub fn is_connected(cfg: &Value) -> bool {
    cfg.get("url")
        .and_then(Value::as_str)
        .and_then(token_for)
        .is_some()
}

/// Have the shell read the tokens again; `rotate` renews the OAuth link's
/// first (GitHub refused it).
pub async fn renew(rotate: bool) {
    // One renewal at a time: a request refused while another renews waits
    // for that rotation, then reads its new token, instead of republishing
    // the refused one meanwhile.
    static RENEWING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = RENEWING.lock().await;
    // At most one rotation a minute: a GitHub that keeps refusing the new
    // token too (a probe of its servers renews, and the new token checks
    // them again) would otherwise rotate it in a loop. In between the
    // tokens are only read again, which changes nothing.
    static LAST_ROTATION: Mutex<Option<Instant>> = Mutex::new(None);
    let rotate = rotate && {
        let mut last = LAST_ROTATION.lock().unwrap_or_else(|p| p.into_inner());
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(60));
        if due {
            *last = Some(Instant::now());
        }
        due
    };
    // A renewal that never answers (a refresh request the server holds
    // open) gives up, so the lock above can't stay held: the tokens stay
    // as they were, as after a failed refresh.
    if let Some(renewer) = RENEWER.get() {
        if tokio::time::timeout(RENEW_DEADLINE, renewer(rotate))
            .await
            .is_err()
        {
            tracing::warn!(target: "mcp_github", rotate, "renewing the GitHub token timed out");
        }
    }
}

/// How long a renewal (reading the tokens, and rotating the OAuth link's)
/// may take, response bodies included.
const RENEW_DEADLINE: Duration = Duration::from_secs(30);

/// Check again every server that signs in through GitHub: the sign-in just
/// changed.
pub fn reprobe() {
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        return;
    };
    for (name, cfg) in registry::list_all() {
        if names(&cfg) {
            status::forget(&name);
            rt.spawn(async move {
                status::probe_and_cache(&name).await;
            });
        }
    }
}
