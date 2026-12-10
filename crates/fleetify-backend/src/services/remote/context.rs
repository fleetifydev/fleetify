//! What the agent of a session with attached servers is told about them:
//! one line per server, then which tools act where. Fleetify's own agent
//! in a session that runs on a server is told about that server too
//! ([`run_server_block`]). Each bridge carries the
//! block in its system prompt, or, when it has none, in front of the first
//! message after the attachments change (`routers::chat`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

use super::attachments::{AttachedServer, AttachmentView};
use super::model::Policy;
use super::probe::{Platform, ProbeResult};
use super::ssh_cmd::SshDest;

/// The block telling the agent about `servers`, described with what
/// `probes` (by connection id) found on each; empty when there are none.
///
/// ```text
/// Attached servers:
/// - staging (ubuntu@10.0.0.5, Linux x86_64, working dir /srv/app), policy: ask first
/// Your own tools (Bash, Read, Edit, …) act on this computer. To act on a server, use its server_<name> tools, e.g. server_staging__run_command.
/// ```
///
/// A part that isn't known (no probe, no folder) is left out; a Windows
/// server's part list says "PowerShell" after its system. For a session
/// that runs on a server, `run_server` names it: the agent's own tools act
/// there, not on this computer.
pub fn attached_servers_block(
    servers: &[AttachedServer],
    probes: &HashMap<String, ProbeResult>,
    run_server: Option<&str>,
) -> String {
    let Some(first) = servers.first() else {
        return String::new();
    };
    let mut out = String::from("Attached servers:\n");
    for server in servers {
        let probe = probes.get(&server.connection.id);
        let mut parts = Vec::new();
        let dest = SshDest::from_connection(&server.connection).label();
        if !dest.is_empty() {
            parts.push(dest);
        }
        if let Some(system) = probe
            .map(|p| format!("{} {}", p.os, p.arch).trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            parts.push(system);
        }
        if probe.is_some_and(is_windows) {
            parts.push("PowerShell".to_owned());
        }
        if let Some(dir) = server
            .workdir
            .clone()
            .or_else(|| probe.map(|p| p.home.clone()))
            .filter(|d| !d.is_empty())
        {
            parts.push(format!("working dir {dir}"));
        }
        let name = &server.connection.name;
        let policy = policy_words(server.connection.policy);
        let _ = if parts.is_empty() {
            writeln!(out, "- {name}, policy: {policy}")
        } else {
            writeln!(out, "- {name} ({}), policy: {policy}", parts.join(", "))
        };
    }
    let _ = match run_server {
        Some(run_server) => write!(
            out,
            "Your own tools (Bash, Read, Edit, …) act on {run_server}. To act on another \
             server, use its server_<name> tools, e.g. server_{}__run_command.",
            first.slug
        ),
        None => write!(
            out,
            "Your own tools (Bash, Read, Edit, …) act on this computer. To act on a server, \
             use its server_<name> tools, e.g. server_{}__run_command.",
            first.slug
        ),
    };
    out
}

/// What Fleetify's own agent is told about the server its session runs
/// on, ahead of the attached servers' block:
///
/// ```text
/// You work on staging in /srv/app. Your file and command tools act there.
/// System: Linux x86_64.
/// ```
///
/// The system line is left out when `probe` doesn't know it. A Windows
/// server adds a line saying commands run in Windows PowerShell 5.1.
pub fn run_server_block(server: &AttachedServer, probe: Option<&ProbeResult>) -> String {
    let workdir = server
        .workdir
        .clone()
        .or_else(|| probe.map(|p| p.home.clone()))
        .unwrap_or_default();
    let mut out = format!(
        "You work on {} in {workdir}. Your file and command tools act there.",
        server.connection.name
    );
    if let Some(system) = probe
        .map(|p| format!("{} {}", p.os, p.arch).trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        let _ = write!(out, "\nSystem: {system}.");
    }
    if probe.is_some_and(is_windows) {
        out.push_str("\nCommands run in Windows PowerShell 5.1.");
    }
    out
}

/// Whether `probe` found a Windows server.
fn is_windows(probe: &ProbeResult) -> bool {
    probe.platform == Platform::Windows
}

/// A server's policy as Settings → Remote names it, in lowercase.
fn policy_words(policy: Policy) -> &'static str {
    match policy {
        Policy::ReadOnly => "read only",
        Policy::Ask => "ask first",
        Policy::Full => "full",
    }
}

/// What a CLI agent is told about the read-only server it runs on. Its own
/// words for a refusal are that the user said no, and the user was never
/// asked.
pub fn read_only_block(server: &str) -> String {
    format!(
        "You work on {server}, which the user made read only. Whatever could change it is \
         turned down, without the user being asked. When a task needs that, say so in your reply."
    )
}

/// A hash of what the agent is told about `servers` (their attachment
/// views) and about the server it runs on. Marks the last list an agent with no system-prompt slot was told
/// about (`SessionManager::servers_announced`).
pub fn announcement_marker(servers: &[AttachedServer], on_read_only: bool) -> u64 {
    let views: Vec<AttachmentView> = servers.iter().map(AttachmentView::from).collect();
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(&views)
        .unwrap_or_default()
        .hash(&mut hasher);
    on_read_only.hash(&mut hasher);
    hasher.finish()
}
