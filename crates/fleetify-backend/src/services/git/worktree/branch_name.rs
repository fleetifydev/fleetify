//! Branch names: a session's branch, its numbered rounds, and the checks a
//! name passes before it reaches git.

use super::*;

fn branch_safe() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[^A-Za-z0-9._/-]+").unwrap())
}

pub(super) fn slug(value: &str) -> String {
    let cleaned = branch_safe().replace_all(value, "-");
    let trimmed = cleaned.trim_matches(|c| c == '-' || c == '/');
    let s: String = trimmed.chars().take(48).collect();
    if s.is_empty() {
        "session".into()
    } else {
        s
    }
}

pub fn compute_branch_name(label: Option<&str>, session_id: &str) -> String {
    let id_short: String = session_id.chars().take(8).collect();
    format!("fleet/{}-{}", slug(label.unwrap_or(session_id)), id_short)
}

/// Read the round number off a branch's trailing `-r<N>` suffix.
/// Round-1 branches carry no suffix, so an absent/garbage suffix → 1.
pub fn parse_round(branch: &str) -> u32 {
    if let Some(idx) = branch.rfind("-r") {
        let tail = &branch[idx + 2..];
        if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = tail.parse::<u32>() {
                if n >= 1 {
                    return n;
                }
            }
        }
    }
    1
}

/// `fleet/<slug>-<sid8>` for round 1; `…-r<N>` for round N≥2.
pub fn compute_round_branch(label: Option<&str>, session_id: &str, round: u32) -> String {
    let base = compute_branch_name(label, session_id);
    if round <= 1 {
        base
    } else {
        format!("{base}-r{round}")
    }
}

/// `Err` when `name`, a branch from the request, isn't a branch name git
/// takes, or is one it would take for an option.
pub(super) fn check_branch_name(name: &str) -> Result<(), WorktreeError> {
    if fleetify_core::git::is_valid_branch_name(name) {
        Ok(())
    } else {
        Err(WorktreeError(format!(
            "{name:?} isn't a valid git branch name"
        )))
    }
}

/// [`check_branch_name`] for a base to start from, which may also be `HEAD`.
pub(super) fn check_base_name(name: &str) -> Result<(), WorktreeError> {
    if name == "HEAD" {
        Ok(())
    } else {
        check_branch_name(name)
    }
}
