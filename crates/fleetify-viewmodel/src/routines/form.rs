//! What the form that makes or changes a routine knows
//! (`NewRoutineForm`, `SessionPicker`).

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::Arc;

use fleetify_client::protocol::Session;

use super::{Routine, Target};
use crate::agents::models::AUTO;
use crate::agents::modes::current;
use crate::agents::{modes, Lineup};
use crate::clock;

/// How many folders are suggested.
const MOST_FOLDERS: usize = 8;

/// `name` as the name of a routine: "PR review digest" is "pr-review-digest".
pub fn file_name(name: &str) -> String {
    let name = name.to_lowercase();
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join("-")
}

/// The sessions a routine can work in: the user's own, `fleet` being the one
/// that Fleet uses itself.
pub fn sessions_of_user(sessions: &[Arc<Session>], fleet: Option<&str>) -> Vec<Arc<Session>> {
    let is_theirs = |session: &&Arc<Session>| {
        Some(&*session.id) != fleet
            && session.archived_at.is_none()
            && session.title.trim() != "New chat"
    };
    sessions.iter().filter(is_theirs).cloned().collect()
}

/// The ones that fit `query`, the last used first.
pub fn sessions_found(sessions: &[Arc<Session>], query: &str) -> Vec<Arc<Session>> {
    let query = query.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&query);
    let fits = |session: &&Arc<Session>| has(&session.title) || has(&session.project_path);
    let mut found: Vec<_> = sessions.iter().filter(fits).cloned().collect();
    found.sort_by_key(|session| Reverse(last_used(session)));
    found
}

/// When a session was used last, in Unix milliseconds.
pub fn last_used(session: &Session) -> Option<i64> {
    let at = session
        .last_accessed
        .as_ref()
        .unwrap_or(&session.created_at);
    clock::parse(at)
}

/// The folders the user works in, each once.
pub fn folders(sessions: &[Arc<Session>]) -> Vec<String> {
    let mut seen = HashSet::new();
    let paths = sessions.iter().map(|session| &session.project_path);
    let paths = paths.filter(|path| !path.is_empty() && seen.insert(*path));
    paths.take(MOST_FOLDERS).cloned().collect()
}

/// The ones to suggest once `typed` is in the field.
pub fn folders_found(folders: &[String], typed: &str) -> Vec<String> {
    let looked_for = typed.to_lowercase();
    let fits = |path: &&String| path.to_lowercase().contains(&looked_for) && *path != typed;
    folders.iter().filter(fits).cloned().collect()
}

impl Routine {
    /// Whether it can be saved.
    pub fn is_complete(&self) -> bool {
        let is_there = |text: &str| !text.trim().is_empty();
        let has_place = match self.target {
            Target::New => is_there(&self.project_path),
            Target::Resume => self.resume_session_id.is_some(),
        };
        is_there(&self.name) && is_there(&self.description) && has_place
    }

    /// As it is saved.
    #[must_use]
    pub fn tidied(mut self) -> Self {
        for text in [
            &mut self.name,
            &mut self.description,
            &mut self.instructions,
            &mut self.project_path,
        ] {
            *text = text.trim().to_owned();
        }
        self.resume_session_id
            .take_if(|_| self.target == Target::New);
        self
    }

    /// Readies a new one for the form: with the folder that the user worked in
    /// last, and an agent that they have. `sessions` are theirs.
    pub fn begin(&mut self, sessions: &[Arc<Session>], lineup: &Lineup) {
        if let Some(last) = sessions.first().filter(|_| self.project_path.is_empty()) {
            self.project_path.clone_from(&last.project_path);
        }
        self.use_known_agent(lineup);
    }

    /// Has it use an agent that the user has, should its own not be there.
    pub fn use_known_agent(&mut self, lineup: &Lineup) {
        let groups = lineup.groups(&self.provider, &[]);
        let mut known = groups
            .iter()
            .filter(|group| group.id != AUTO && !group.models.is_empty())
            .peekable();
        let first = known.peek().copied();
        if known.any(|group| group.agent() == self.provider) {
            return;
        }
        if let Some((group, model)) = first.and_then(|group| Some((group, group.models.first()?))) {
            self.use_model(group.agent(), &model.id, lineup);
        }
    }

    /// Has it use `model` of `agent`. A mode that this agent doesn't have
    /// becomes its first.
    pub fn use_model(&mut self, agent: &str, model: &str, lineup: &Lineup) {
        agent.clone_into(&mut self.provider);
        model.clone_into(&mut self.model_id);
        let permission = modes::permission_of(&lineup.agents, agent);
        let all = permission.modes();
        if current(&all, &self.permission_mode).is_none() {
            self.permission_mode = permission.first_mode();
        }
    }
}
