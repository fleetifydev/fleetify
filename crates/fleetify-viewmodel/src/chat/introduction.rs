//! A session that has a folder but no messages: its agent takes a look at the
//! project before the user's first task (`chat/chat-view.tsx`).

use fleetify_client::protocol::Session;
use fleetify_content::directives::neutralize;

use super::{History, Role, Transcript};
use crate::fleet::face::agent_name;
use crate::sessions::list::folder_name;

/// What the agent is told. The backend knows the mark it starts with: it takes
/// it off and keeps no message of it.
pub const PROMPT: &str = "[fleet:auto-intro]\n\
    Quickly identify this project. Don't explore deeply — \
    look at README / package.json / pyproject.toml only.\n\n\
    Reply EXACTLY in this format:\n\n\
    **<2–4 word project name>**\n\
    <one short sentence describing what it is>";

/// What the chat says before the agent does.
pub const LOOKS: &str = "Taking a quick look at the project before we get started…";
/// What it says after that.
pub const READY: &str = "Ready when you are — what should we work on?";

const SETTING: &str = "welcome-ctx-";

/// The message that says how the agent is set up. With it, the introduction is
/// on.
pub fn setting_id(session: &str) -> String {
    format!("{SETTING}{session}")
}

pub fn looks_id(session: &str) -> String {
    format!("welcome-peek-{session}")
}

pub fn ready_id(session: &str) -> String {
    format!("welcome-ready-{session}")
}

/// What the app shows by itself isn't a part of the conversation.
fn is_own(id: &str) -> bool {
    let own = ["welcome-", "warn-", "attempt-", "error-"];
    own.iter().any(|start| id.starts_with(start))
}

/// Whether anything was said in `chat`.
pub fn has_begun(chat: &Transcript) -> bool {
    chat.messages.iter().any(|message| !is_own(&message.id))
}

/// Whether the user wrote something in it.
pub fn has_users(chat: &Transcript) -> bool {
    let mut messages = chat.messages.iter();
    messages.any(|message| message.role == Role::User && !message.id.starts_with("attempt-"))
}

/// Whether nothing was said in `chat` yet and no turn runs: where its session
/// works can still be picked over the composer.
pub fn is_unused(chat: &Transcript) -> bool {
    let is_on = |id: &str| id.starts_with(SETTING);
    let History {
        loaded,
        ref trouble,
        ..
    } = chat.history;
    loaded
        && trouble.is_none()
        && !chat.turn.running
        && !has_begun(chat)
        && !chat.messages.iter().any(|message| is_on(&message.id))
}

/// The title that a session has until its agent named the project.
pub fn title(session: &Session) -> String {
    match folder_name(&session.project_path) {
        "" => "Session".to_owned(),
        name => neutralize(name),
    }
}

/// "Working in **shop** with **Claude Code Opus 5.5** · Ask permission."
pub fn setting(session: &Session) -> String {
    let agent = match agent_name(&session.tool) {
        "" | "Custom" => capital(&session.tool),
        name => name.to_owned(),
    };
    let agent = match session.model_name.as_deref().filter(|id| !id.is_empty()) {
        Some("default") => format!("**{agent}** on its configured model"),
        model => format!("**{agent} {}**", model.map_or("default model", model_name)),
    };
    let mode = match &*session.permission_mode {
        "default" => "Ask permission",
        "acceptEdits" => "Auto-accept edits",
        "bypassPermissions" => "Full auto",
        "plan" => "Plan only",
        other => other,
    };
    format!("Working in **{}** with {agent} · {mode}.", title(session))
}

fn model_name(id: &str) -> &str {
    match id {
        "claude-opus-5-5" => "Opus 5.5",
        "claude-opus-4-8" => "Opus 4.8",
        "claude-opus-4-7" => "Opus 4.7",
        "claude-sonnet-4-6" => "Sonnet 4.6",
        "claude-haiku-4-5-20251001" => "Haiku 4.5",
        id => id,
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next();
    first.map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// What the agent answered, once it has.
pub fn answer(chat: &Transcript) -> Option<String> {
    let mut messages = chat.messages.iter().rev();
    let last = messages.find(|one| one.role == Role::Assistant && !is_own(&one.id))?;
    let texts: Vec<_> = last
        .content
        .iter()
        .filter_map(|block| block.text())
        .collect();
    Some(texts.join("\n"))
}

/// The project's name in an `answer`: the first words between two `**`.
pub fn name_in(answer: &str) -> Option<String> {
    const LONGEST: usize = 60;
    let mut rest = answer;
    while let Some(at) = rest.find("**") {
        rest = &rest[at + 2..];
        let name = rest
            .split("**")
            .next()
            .filter(|name| name.len() < rest.len());
        let fits = |name: &&str| {
            (1..=LONGEST).contains(&name.chars().count()) && !name.contains(['*', '\n'])
        };
        if let Some(name) = name.filter(fits).map(str::trim) {
            return (!name.is_empty()).then(|| neutralize(name));
        }
    }
    None
}
