//! The permission modes a spawned agent may start in, and the hints that
//! name them.

/// How much an agent may do without asking, the scale every provider's
/// modes sit on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PermTier {
    Plan,
    Ask,
    AcceptEdits,
    Auto,
}

/// The tier a free-text hint names: "full auto", "always proceed",
/// "accept edits", "plan only", "ask first", … `None` when it names none.
pub(super) fn hint_tier(h: &str) -> Option<PermTier> {
    let has = |words: &[&str]| words.iter().any(|w| h.contains(w));
    // Before "ask": "don't ask" and "never ask" mean the opposite. A bare
    // "auto" comes after "edit": "auto-accept edits" means accepting edits.
    if has(&[
        "bypass",
        "full auto",
        "autopilot",
        "yolo",
        "danger",
        "always",
        "skip",
        "don't ask",
        "dont ask",
        "never ask",
        "no prompt",
        "trust",
    ]) {
        Some(PermTier::Auto)
    } else if has(&["accept", "edit"]) {
        Some(PermTier::AcceptEdits)
    } else if has(&["auto"]) {
        Some(PermTier::Auto)
    } else if has(&["plan", "read-only", "read only", "readonly"]) {
        Some(PermTier::Plan)
    } else if has(&["ask", "default", "review", "request", "confirm", "approv"]) {
        Some(PermTier::Ask)
    } else {
        None
    }
}

/// Each tier's mode ids across providers, the provider's own word first
/// found in its list: Antigravity's `always-proceed`, Kimi's `yolo`,
/// Copilot's `autopilot`, Cursor's `agent` and OpenCode's `build` all run
/// without asking. Cursor has no mode that asks before acting; its `ask` is
/// read-only, below asking, so an ask hint never lands on its `agent`.
pub(super) fn tier_ids(tier: PermTier) -> &'static [&'static str] {
    match tier {
        PermTier::Auto => &[
            "bypassPermissions",
            "always-proceed",
            "yolo",
            "autopilot",
            "agent",
            "build",
            "never",
        ],
        PermTier::AcceptEdits => &["acceptEdits", "proceed-in-sandbox", "on-request"],
        PermTier::Plan => &["plan"],
        PermTier::Ask => &["default", "request-review", "ask", "untrusted"],
    }
}

/// Codex has an approval and a sandbox axis, not a mode list. A spawn sets
/// its approval policy, the values its settings show, and its bridge picks
/// the sandbox from it. No approval alone is read-only, so Codex has no plan.
pub(super) const CODEX_SPAWN_MODES: &[(&str, &str)] = &[
    ("untrusted", "Ask before commands"),
    ("on-request", "Ask when it decides to"),
    ("never", "Never ask, full access"),
];

/// `(id, label)` of every permission mode `provider_id` offers, its default
/// first. Empty when the provider has no modes axis.
pub fn spawn_modes(provider_id: &str) -> Vec<(&'static str, &'static str)> {
    use crate::providers::capabilities::{permission_capability, PermissionCapability};
    match permission_capability(provider_id) {
        PermissionCapability::Modes { modes, .. } => {
            modes.iter().map(|m| (m.id, m.label)).collect()
        }
        PermissionCapability::ApprovalSandbox { .. } => CODEX_SPAWN_MODES.to_vec(),
        _ => Vec::new(),
    }
}

/// Map a permission hint to a mode id `provider_id` offers. The hint may be
/// the provider's own id or label, or plain words for a tier ("full auto",
/// "plan"), which take the provider's mode for that tier: a Fleet asking for
/// "bypassPermissions" gets Antigravity's `always-proceed`. `None` when the
/// provider has no modes axis, the hint names no tier, or the provider has
/// no mode for it; the session then starts in the provider's default.
pub fn resolve_permission(provider_id: &str, hint: &str) -> Option<&'static str> {
    let h = hint.trim().to_lowercase();
    if h.is_empty() {
        return None;
    }
    let modes = spawn_modes(provider_id);
    // 1. the provider's own id or label (case-insensitive)
    if let Some((id, _)) = modes
        .iter()
        .find(|(id, label)| id.to_lowercase() == h || label.to_lowercase() == h)
    {
        return Some(id);
    }
    // 2. a tier → the provider's mode for it
    let tier = hint_tier(&h)?;
    tier_ids(tier)
        .iter()
        .find_map(|want| modes.iter().find(|(id, _)| id == want).map(|(id, _)| *id))
}
