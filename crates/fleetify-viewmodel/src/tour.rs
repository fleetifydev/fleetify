//! The tour of the first launch (`onboarding/first-launch-tour.tsx`): what it
//! points at, and what it says there.

/// A part of the window that the tour shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spot {
    Sidebar,
    NewSession,
    Composer,
    /// Where the settings open from.
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub spot: Spot,
    pub title: &'static str,
    pub body: String,
}

/// The steps, in their order. `new_session` and `enhance` are the shortcuts
/// that open a session and improve what is written, as the system shows them.
pub fn steps(new_session: &str, enhance: &str) -> [Step; 4] {
    [
        Step {
            spot: Spot::Sidebar,
            title: "Your fleet of agents.",
            body: "Every chat in Fleet is its own agent — running in parallel, with its own \
                   folder, model, and permissions. New agents land here."
                .to_owned(),
        },
        Step {
            spot: Spot::NewSession,
            title: "Spawn a new agent.",
            body: format!(
                "Hit New session (or {new_session}) to start a fresh chat. Mix providers freely \
                 — one agent on Claude, another on Codex, side by side."
            ),
        },
        Step {
            spot: Spot::Composer,
            title: "Where you talk to Fleet.",
            body: format!(
                "Type or paste your task. Use @ to drop in files, agents, or folders. Drag \
                 screenshots straight in. Bottom-left has permissions (Ask / Auto / Plan / \
                 Bypass), + for attachments, and {enhance} to enhance a rough prompt. \
                 Bottom-right picks the provider, model, and reasoning effort. Enter sends, Esc \
                 aborts mid-response."
            ),
        },
        Step {
            spot: Spot::Settings,
            title: "Providers, keys, and budget.",
            body: "Your API keys, default provider, and monthly cost cap all live in Settings. \
                   Nothing leaves your machine that you didn't put there."
                .to_owned(),
        },
    ]
}
