//! The agent's own verdict: when it refuses to work for want of a
//! sign-in, that beats the files until something says otherwise.

use super::*;

//
// Credentials on disk can outlive the sign-in they record: Grok's refresh
// token can be revoked server-side (`invalid_grant`) while its auth.json stays
// put, and on macOS an expired Cursor login is still a keychain item. When the
// agent itself refuses to work for want of a sign-in, that verdict beats the
// files until something says otherwise: a credential file it reads is
// rewritten (a login wrote it), a Fleetify key it uses changes, a sign-in
// Fleetify ran finishes cleanly, or the agent works again. System account
// only: a saved account's agent runs with its own config dir.

/// When an agent refused, and a fingerprint of the Fleetify keys it read then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Refusal {
    at: SystemTime,
    keys: u64,
}

#[cfg(not(test))]
pub(super) fn with_refusals<R>(f: impl FnOnce(&mut HashMap<String, Refusal>) -> R) -> R {
    static REFUSALS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Refusal>>> =
        std::sync::OnceLock::new();
    let mut refusals = REFUSALS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut refusals)
}

#[cfg(test)]
thread_local! {
    /// Test seam: each test thread keeps its own refusals, so one test's
    /// refusal never shows up in another test's scan.
    pub(super) static TEST_REFUSALS: std::cell::RefCell<HashMap<String, Refusal>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
pub(super) fn with_refusals<R>(f: impl FnOnce(&mut HashMap<String, Refusal>) -> R) -> R {
    TEST_REFUSALS.with(|r| f(&mut r.borrow_mut()))
}

/// The agent refused to work because it isn't signed in: a `LoginRequired`
/// from its bridge, or a sign-in error from its model discovery.
pub fn note_sign_in_rejected(agent_id: &str) {
    let Some(spec) = crate::providers::find_agent(agent_id) else {
        return;
    };
    record_refusal(agent_id, fleetify_keys_fingerprint(spec));
}

/// [`note_sign_in_rejected`] by a process given the Fleetify keys with the
/// fingerprint `keys` ([`keys_fingerprint_given`]). Only a verdict on the
/// current keys counts: one on keys since replaced (a probe started before
/// the shell pushed them) neither replaces the slot, which may hold a
/// refusal of the current keys, nor adds a refusal that is already stale.
pub fn note_sign_in_rejected_with(agent_id: &str, keys: u64) {
    if keys_current(agent_id, keys) {
        record_refusal(agent_id, keys);
    }
}

/// [`note_signed_in`] by a process given the Fleetify keys with the
/// fingerprint `keys`: it clears a refusal only if those are the current
/// keys, since working with replaced keys says nothing about the current ones.
pub fn note_signed_in_with(agent_id: &str, keys: u64) {
    if keys_current(agent_id, keys) {
        note_signed_in(agent_id);
    }
}

/// Whether `keys` is the fingerprint of `agent_id`'s Fleetify keys now.
fn keys_current(agent_id: &str, keys: u64) -> bool {
    crate::providers::find_agent(agent_id)
        .is_some_and(|spec| fleetify_keys_fingerprint(spec) == keys)
}

fn record_refusal(agent_id: &str, keys: u64) {
    let refusal = Refusal {
        at: SystemTime::now(),
        keys,
    };
    with_refusals(|r| r.insert(agent_id.to_string(), refusal));
}

/// The agent worked, or a sign-in Fleetify ran for it finished cleanly:
/// forget an earlier refusal.
pub fn note_signed_in(agent_id: &str) {
    with_refusals(|r| r.remove(agent_id));
}

/// The fingerprint of `agent_id`'s Fleetify keys (see
/// [`fleetify_keys_fingerprint`]) with `provider`'s key taken as `key`, the
/// value a process was given; `None` for an id that isn't an agent.
pub fn keys_fingerprint_given(agent_id: &str, provider: &str, key: Option<&str>) -> Option<u64> {
    let spec = crate::providers::find_agent(agent_id)?;
    Some(fingerprint_with(spec, |p| {
        if p == provider {
            key.map(str::to_string)
        } else {
            fleetify_key(p)
        }
    }))
}

/// Has the agent refused to work since its credentials last changed?
pub fn sign_in_rejected(spec: &ProviderSpec, ctx: &AuthCtx) -> bool {
    let Some(refusal) = with_refusals(|r| r.get(spec.id).copied()) else {
        return false;
    };
    let renewed = fleetify_keys_fingerprint(spec) != refusal.keys
        || sign_in_files(ctx, spec)
            .iter()
            .any(|f| modified_after(f, refusal.at));
    if renewed {
        // Forget it, unless a newer refusal arrived meanwhile.
        with_refusals(|r| {
            if r.get(spec.id) == Some(&refusal) {
                r.remove(spec.id);
            }
        });
    }
    !renewed
}

/// Turn agents in a System-account scan to signed out where the agent has
/// refused to work since its credentials last changed. The scan keeps what
/// the credentials say; this runs on every read of it, so a refusal or a
/// recovery shows at once.
pub fn apply_sign_in_verdicts(scan: &mut HashMap<String, Value>) {
    if with_refusals(|r| r.is_empty()) {
        return;
    }
    let ctx = AuthCtx::system();
    for (id, row) in scan.iter_mut() {
        if row.get("authenticated").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        if let Some(spec) = crate::providers::find_agent(id) {
            if sign_in_rejected(spec, &ctx) {
                row["authenticated"] = Value::Bool(false);
            }
        }
    }
}

pub(super) fn modified_after(path: &Path, t: SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|modified| modified > t)
}

/// The files a sign-in writes: those the indicators read, plus the profile
/// cache `cursor-agent login` rewrites (on macOS, where Cursor's tokens are
/// keychain items, the only file that changes).
pub(super) fn sign_in_files(ctx: &AuthCtx, spec: &ProviderSpec) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = spec
        .auth_indicators
        .iter()
        .filter_map(|ind| indicator_file(ctx, ind))
        .collect();
    if spec.id == "cursor-cli" {
        files.push(
            ctx.config_dir("CURSOR_CONFIG_DIR", "", ".cursor")
                .join("cli-config.json"),
        );
    }
    files
}

/// The file an indicator reads, if it reads one.
pub(super) fn indicator_file(ctx: &AuthCtx, ind: &AuthIndicator) -> Option<PathBuf> {
    match *ind {
        AuthIndicator::HomeDir { path } | AuthIndicator::JsonFieldPresent { path, .. } => {
            Some(ctx.home.join(path))
        }
        AuthIndicator::ConfigFile {
            env,
            env_subdir,
            home_dir,
            file,
            ..
        }
        | AuthIndicator::JwtInFile {
            env,
            env_subdir,
            home_dir,
            file,
            ..
        }
        | AuthIndicator::YamlKey {
            env,
            env_subdir,
            home_dir,
            file,
            ..
        } => Some(ctx.config_dir(env, env_subdir, home_dir).join(file)),
        AuthIndicator::ProviderKey {
            env,
            home_dir,
            file,
            ..
        }
        | AuthIndicator::YamlLocalEndpoint {
            env,
            home_dir,
            file,
            ..
        } => Some(ctx.config_dir(env, "", home_dir).join(file)),
        AuthIndicator::EnvVar { .. }
        | AuthIndicator::OsCredential { .. }
        | AuthIndicator::FleetifyKey { .. } => None,
    }
}

/// A fingerprint of the Fleetify keys the agent reads, to tell when one has
/// changed. The keys themselves aren't kept.
pub(super) fn fleetify_keys_fingerprint(spec: &ProviderSpec) -> u64 {
    fingerprint_with(spec, fleetify_key)
}

/// The fingerprint over the keys `key` gives for the agent's Fleetify-key
/// indicators.
fn fingerprint_with(spec: &ProviderSpec, key: impl Fn(&str) -> Option<String>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for ind in spec.auth_indicators {
        if let AuthIndicator::FleetifyKey { provider } = *ind {
            key(provider).hash(&mut h);
        }
    }
    h.finish()
}
