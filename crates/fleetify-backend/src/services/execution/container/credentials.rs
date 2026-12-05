//! Getting a session authenticated on the other side of the container
//! boundary.
//!
//! Three tiers, tried in order. This is deliberately NOT "mount the host
//! home" — that hands every provider's session token to a container running
//! repository code, which is the failure Anthropic's own dev-container
//! guidance calls out.
//!
//! * **Tier A — env injection (always on).** Forward the provider's own
//!   documented key/token variable and rewrite host-loopback base URLs so
//!   they resolve from inside. Narrow, auditable, no host state exposed.
//! * **Tier B — a copy of the provider's sign-in file (opt-in per session).**
//!   Copy only the file(s) holding that provider's login into the container's
//!   own home when Fleetify provisions it. Never `$HOME`, never `~/.ssh`, and
//!   never a mount. The only path that carries an OAuth subscription login
//!   rather than an API key.
//!
//!   Not a mount, because these CLIs write their folder back: refreshed
//!   tokens, transcripts, settings. A read-only mount makes the refresh fail
//!   in a way that looks like a login bug. A read-write one hands the
//!   container the folder's settings, hooks and MCP config, which the CLI on
//!   this machine runs commands from. A copy gives the container a login of
//!   its own to refresh, and nothing to write back. The cost: a token the
//!   container refreshes stays in the container, so with a provider that
//!   rotates refresh tokens one side's refresh can sign the other out.
//! * **Tier C — in-container login (fallback).** Nothing crosses. When Tier A
//!   found no credential and Tier B is off, say so BEFORE spawning, naming
//!   the container and the fix, instead of letting the CLI fail mid-stream.

use crate::services::execution::container::providers::{
    spec_for, ContainerSupport, ProviderContainerSpec,
};

/// One sign-in file to copy into a container (Tier B).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialCopy {
    /// The file on this machine.
    pub source: std::path::PathBuf,
    /// Where it goes, relative to the container user's `$HOME`.
    pub target: &'static str,
}

/// What crosses the boundary for one (provider, session) pair.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// `-e` pairs to place ahead of the container id.
    pub envs: Vec<(String, String)>,
    /// Sign-in files to copy into the container's own home (Tier B), when
    /// Fleetify provisions it.
    pub copies: Vec<CredentialCopy>,
    /// Set when nothing usable crossed. A user-facing message, not an error:
    /// the caller turns it into a pre-flight refusal so the reason is visible
    /// instead of the CLI's own opaque auth failure.
    pub missing_credential: Option<String>,
    /// Something to tell the user that is not a refusal, shown as a setup
    /// step when the container is provisioned.
    pub note: Option<String>,
}

/// The name a container resolves to reach a service on the host.
///
/// Docker Desktop provides it automatically; on Linux the daemon needs
/// `--add-host=host.docker.internal:host-gateway`, which the provisioning
/// path adds.
pub const HOST_GATEWAY: &str = "host.docker.internal";

/// Rewrite a URL whose host is the loopback interface so it resolves from
/// inside a container.
///
/// `ANTHROPIC_BASE_URL=http://127.0.0.1:4000` means *the container itself*
/// once inside, so a proxy-backed session silently talks to nothing and the
/// agent runs unauthenticated — no error, just wrong answers. Non-loopback
/// URLs pass through untouched.
///
/// The host is compared exactly, never by substring: a naive
/// `replace("localhost", …)` would rewrite `https://localhost.evil.com` too.
pub fn rewrite_loopback(url: &str) -> String {
    const LOOPBACK: &[&str] = &["127.0.0.1", "localhost", "0.0.0.0", "[::1]", "::1"];

    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let after = scheme_end + 3;
    // The authority runs to the first `/`, `?` or `#`.
    let auth_end = url[after..]
        .find(['/', '?', '#'])
        .map(|i| after + i)
        .unwrap_or(url.len());
    let authority = &url[after..auth_end];
    // Strip any userinfo, then split the port off the host.
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(i) => (&authority[..=i], &authority[i + 1..]),
        None => ("", authority),
    };
    let (host, port) = match hostport.rfind(':') {
        // Only treat the tail as a port when it is all digits, so an IPv6
        // literal's internal colons are not mistaken for one.
        Some(i) if hostport[i + 1..].chars().all(|c| c.is_ascii_digit()) => {
            (&hostport[..i], &hostport[i..])
        }
        _ => (hostport, ""),
    };
    if !LOOPBACK.contains(&host) {
        return url.to_string();
    }
    format!(
        "{}{}{}{}{}",
        &url[..after],
        userinfo,
        HOST_GATEWAY,
        port,
        &url[auth_end..]
    )
}

/// Rewrite every loopback URL in an env list in place. Applied to the pairs a
/// bridge already built (proxy base URLs, `FLEETIFY_BACKEND_URL`, …) before
/// they become `-e` flags.
pub fn rewrite_loopback_envs(envs: &mut [(String, String)]) {
    for (_, v) in envs.iter_mut() {
        if v.contains("://") {
            *v = rewrite_loopback(v);
        }
    }
}

/// A GitHub Actions installation token. Copilot CLI requires a *user-scoped*
/// token and rejects these with a confusing error, so we catch it ourselves
/// rather than forwarding a credential we know cannot work.
fn is_actions_installation_token(value: &str) -> bool {
    value.starts_with("ghs_")
}

/// Look a credential up for `var`: the host process env first (this is how
/// CI and `.env` supply them), then Fleetify's keyring under the provider's
/// key id.
fn lookup(var: &str, keyring_id: Option<&str>) -> Option<String> {
    if let Ok(v) = std::env::var(var) {
        if !v.trim().is_empty() {
            return Some(v);
        }
    }
    keyring_id.and_then(crate::providers::keys::get_key)
}

/// The keyring id a provider's API key is stored under, when it has one.
/// These are the ids `providers::keys` already uses — not the routing ids.
fn keyring_id_for(provider_id: &str) -> Option<&'static str> {
    match provider_id {
        "grok-build" => Some("grok"),
        _ => None,
    }
}

/// The API key `provider_id` gets from this machine (Tier A): the first of
/// its container profile's `auth_env` names set in the environment or the
/// keyring, as `(name, value)`. A server session forwards it the same way
/// (spec §9.4). None when there is none, or no profile.
pub fn tier_a_key(provider_id: &str) -> Option<(String, String)> {
    tier_a(provider_id, spec_for(provider_id)?).0
}

/// Tier A for `spec`: the key, and why one that was found was skipped
/// (Copilot's Actions installation token), for when no other one is.
fn tier_a(
    provider_id: &str,
    spec: &ProviderContainerSpec,
) -> (Option<(String, String)>, Option<String>) {
    let keyring_id = keyring_id_for(provider_id);
    let mut skipped = None;
    for var in spec.auth_env {
        let Some(value) = lookup(var, keyring_id) else {
            continue;
        };
        if provider_id == "github-copilot" && is_actions_installation_token(&value) {
            // Keep looking — a later variable may hold a real PAT — but
            // remember why this one was skipped.
            skipped = Some(
                "The GitHub token in your environment is an Actions installation token \
                 (ghs_…), which Copilot CLI rejects. Set COPILOT_GITHUB_TOKEN to a \
                 user-scoped fine-grained PAT with the \"Copilot Requests\" permission, or \
                 run `copilot login` inside the container."
                    .to_string(),
            );
            continue;
        }
        return (Some(((*var).to_string(), value)), None);
    }
    (None, skipped)
}

/// Resolve everything that crosses the boundary for one turn.
///
/// `host_home` is the host's home directory, where Tier B's sign-in files
/// are copied from.
pub fn resolve(
    provider_id: &str,
    copy_credentials: bool,
    host_home: Option<&std::path::Path>,
) -> Resolved {
    let mut out = Resolved::default();
    let Some(spec) = spec_for(provider_id) else {
        out.missing_credential = Some(format!(
            "Fleetify has no container profile for '{provider_id}', so it can't tell what \
             credentials that agent needs inside a container."
        ));
        return out;
    };
    if let ContainerSupport::Unsupported(reason) = spec.support {
        out.missing_credential = Some(reason.to_string());
        return out;
    }

    // ── Tier A ──────────────────────────────────────────────────────
    let (key, skipped) = tier_a(provider_id, spec);
    match key {
        Some(pair) => out.envs.push(pair),
        None => out.missing_credential = skipped,
    }

    // ── Tier B ──────────────────────────────────────────────────────
    let copy_chosen = copy_credentials && host_home.is_some();
    if let Some(home) = host_home.filter(|_| copy_credentials) {
        // The sign-in files alone, never the folder around them (see the
        // module docs), and only the ones this machine has.
        let mut looked_for: Vec<std::path::PathBuf> = Vec::new();
        for f in spec.credential_files {
            let source = home.join(f.host);
            if source.is_file() {
                out.copies.push(CredentialCopy {
                    source,
                    target: f.container,
                });
            } else {
                looked_for.push(source);
            }
        }
        // Chosen, the turn runs even with nothing to copy: Claude Code,
        // Cursor and Copilot keep the login in the macOS keychain, and the
        // user may have signed the agent in inside the container. If not,
        // the CLI says so itself. A note says nothing was copied.
        out.missing_credential = None;
        if out.copies.is_empty() && !looked_for.is_empty() {
            out.note = Some(no_file_note(&looked_for));
        }
    }

    // ── Tier C ──────────────────────────────────────────────────────
    if !copy_chosen && out.envs.is_empty() && out.missing_credential.is_none() {
        out.missing_credential = Some(tier_c_message(provider_id, spec.auth_env));
    }

    rewrite_loopback_envs(&mut out.envs);
    out
}

/// How to sign this agent in inside the container.
fn login_hint(provider_id: &str) -> &'static str {
    match provider_id {
        "claude-code" => "run `claude` inside the container and sign in",
        "codex-cli" => "run `codex login` inside the container",
        "kimi-code" => "run `kimi` inside the container and send `/login`",
        "cursor-cli" => "run `cursor-agent login` inside the container",
        "grok-build" => "run `grok login` inside the container",
        "opencode" => "run `opencode auth login` inside the container",
        "github-copilot" => "run `copilot login` inside the container",
        "hermes-agent" => "run `hermes setup` inside the container",
        _ => "sign the agent in inside the container",
    }
}

/// The copy was chosen, but this machine has none of the agent's sign-in
/// files. Not a refusal: it says where Fleetify looked and that the agent
/// goes on with whatever sign-in the container has.
fn no_file_note(looked_for: &[std::path::PathBuf]) -> String {
    let looked: Vec<String> = looked_for.iter().map(|p| p.display().to_string()).collect();
    format!(
        "No sign-in file to copy into the container (looked for {}). Nothing was copied; \
         the agent uses whatever sign-in the container has.",
        looked.join(", ")
    )
}

/// The "nothing crossed" message. Names the variable to set AND the in-
/// container login, because which one applies depends on whether the user has
/// an API key or a subscription.
fn tier_c_message(provider_id: &str, auth_env: &[&str]) -> String {
    let login = login_hint(provider_id);
    match auth_env.first() {
        Some(var) => format!(
            "No credential to pass into the container for this agent. Either set {var} on \
             Fleetify's environment, choose \"Use a copy of my {provider_id} login\" in this \
             session's container settings, or {login}."
        ),
        None => format!(
            "This agent has no environment-variable login, so nothing can be passed into the \
             container. Choose \"Use a copy of my {provider_id} login\" in this session's \
             container settings, or {login}."
        ),
    }
}

#[cfg(test)]
mod tests;
