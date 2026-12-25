//! Which update there is for an install, and whether it may go in without the
//! user (`lib/plugin-update.ts`, `lib/semver.ts`).

use fleetify_client::protocol::{Declares, PluginInstall, PluginManifest, ProviderDeclares};

use crate::js::trim;

/// A newer version of what is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub to: String,
    pub is_major: bool,
    /// Whether it wants a secret that the installed one doesn't.
    pub wants_secret: bool,
    /// Whether it says to bring more that runs code: MCP servers, hooks or
    /// commands.
    pub runs_more: bool,
}

impl Update {
    /// The one from `install` to `latest`, if that is newer.
    pub fn between(install: &PluginInstall, latest: &PluginManifest) -> Option<Self> {
        let (from, to) = (parts(&install.version)?, parts(&latest.version)?);
        if to <= from {
            return None;
        }
        let had = &install.manifest.requires_secrets;
        let is_new = |key: &str| !had.iter().any(|secret| secret.key == key);
        let mut wanted = latest.requires_secrets.iter();
        let (was, now) = (&install.manifest.declares, &latest.declares);
        Some(Self {
            to: latest.version.clone(),
            is_major: to[0] > from[0],
            wants_secret: wanted.any(|secret| is_new(&secret.key)),
            runs_more: now.mcp_servers > was.mcp_servers
                || total(now, |agent| agent.hooks) > total(was, |agent| agent.hooks)
                || total(now, |agent| agent.commands) > total(was, |agent| agent.commands),
        })
    }

    /// Whether it may go in without the user. The backend looks at what is
    /// really in it, and holds it back all the same if it has to.
    pub fn is_safe(&self) -> bool {
        !self.is_major && !self.wants_secret && !self.runs_more
    }

    /// Whether the user should look at it.
    pub fn wants_a_look(&self) -> bool {
        self.is_major || self.wants_secret
    }
}

fn total(declares: &Declares, count: fn(&ProviderDeclares) -> usize) -> usize {
    declares.providers.values().map(count).sum()
}

/// The three numbers that a version begins with, or nothing. What follows them
/// doesn't count.
fn parts(version: &str) -> Option<[u64; 3]> {
    let mut rest = trim(version);
    let mut parts = [0; 3];
    for (at, part) in parts.iter_mut().enumerate() {
        if at > 0 {
            rest = rest.strip_prefix('.')?;
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        *part = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
    }
    Some(parts)
}

/// A version without the brackets and the "v" that changelogs write it with.
pub(super) fn bare_version(version: &str) -> &str {
    let version = unbracketed(trim(version));
    trim(version.strip_prefix(['v', 'V']).unwrap_or(version))
}

pub(super) fn unbracketed(text: &str) -> &str {
    let text = text.strip_prefix('[').unwrap_or(text);
    text.strip_suffix(']').unwrap_or(text)
}

/// Whether two say the same version, however they are written.
pub fn is_same_version(a: &str, b: &str) -> bool {
    let a = bare_version(a);
    !a.is_empty() && a == bare_version(b)
}
