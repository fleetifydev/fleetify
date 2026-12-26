//! The user's servers (`stores/remote-store.ts`): the saved ones with where
//! each connection stands, and ssh's questions.

pub mod attached;
pub mod folders;
mod form;
pub mod run;
pub mod session;
mod words;

use std::collections::HashMap;

use fleetify_client::protocol::{
    Probe, Server, ServerEvent, ServerSetup, ServerState, ServerTest, SshPrompt,
};

pub use form::{changes, is_same_place, Form, Source};
pub use words::{
    defaults, destination, found, in_use, next_step, place, reached, refusal, retry_note, standing,
    where_it_is, Asked, Deed, Found, Step, MODES, POLICIES,
};

/// What is known of the servers.
#[derive(Debug, Clone, Default)]
pub struct Servers {
    all: Vec<Server>,
    /// What the socket said last, by server.
    states: HashMap<String, ServerState>,
    probes: HashMap<String, Probe>,
    /// What was found when a server was tried out before it was saved. Shows
    /// until it has a probe of its own.
    tested: HashMap<String, Probe>,
    /// Oldest first.
    prompts: Vec<SshPrompt>,
    /// The prompt that the user asked to see.
    opened: Option<String>,
    is_listed: bool,
    /// The socket is open, so what it said is newer than any list.
    is_live: bool,
}

impl Servers {
    /// By name.
    pub fn all(&self) -> &[Server] {
        &self.all
    }

    pub fn get(&self, id: &str) -> Option<&Server> {
        self.all.iter().find(|server| server.id == id)
    }

    /// Whether they have been read.
    pub fn is_listed(&self) -> bool {
        self.is_listed
    }

    /// The question to ask now: the one the user opened, else the oldest of a
    /// connection that they started.
    pub fn prompt(&self) -> Option<&SshPrompt> {
        let opened = self.opened.as_ref();
        let mut prompts = self.prompts.iter();
        opened
            .and_then(|id| prompts.find(|prompt| prompt.id == *id))
            .or_else(|| self.prompts.iter().find(|prompt| prompt.interactive))
    }

    /// What ssh asks for the server `id`, by its ID.
    pub fn question_of(&self, id: &str) -> Option<&str> {
        if let Some(ServerState::NeedsYou { prompt_id }) = self.get(id).map(|of| &of.state) {
            return Some(prompt_id);
        }
        let asked = self.prompts.iter().find(|asked| asked.connection_id == id);
        asked.map(|asked| &*asked.id)
    }

    /// Takes what the socket says. Whether the list has to be read again.
    #[must_use]
    pub fn hear(&mut self, event: ServerEvent) -> bool {
        match event {
            ServerEvent::Snapshot {
                states,
                probes,
                prompts,
            } => {
                self.is_live = true;
                self.states = states.into_iter().map(|of| (of.id, of.state)).collect();
                self.probes = probes.into_iter().map(|of| (of.id, of.probe)).collect();
                self.prompts = prompts;
                self.forget_opened();
                self.bring_up_to_date();
                return !self.is_listed || self.states.keys().any(|id| self.get(id).is_none());
            }
            ServerEvent::State(of) => {
                self.states.insert(of.id, of.state);
                self.bring_up_to_date();
            }
            ServerEvent::Probe(of) => {
                self.probes.insert(of.id, of.probe);
                self.bring_up_to_date();
            }
            ServerEvent::Prompt { prompt } => {
                if self.prompts.iter().all(|known| known.id != prompt.id) {
                    self.prompts.push(prompt);
                }
            }
            ServerEvent::PromptClosed { id } => self.drop_prompt(&id),
            ServerEvent::Lost => self.is_live = false,
            ServerEvent::Error { .. } => {}
        }
        false
    }

    /// Takes the list as the backend gave it.
    pub fn list(&mut self, all: Vec<Server>) {
        for server in &all {
            if !(self.is_live && self.states.contains_key(&server.id)) {
                self.record(server);
            }
        }
        self.all = all;
        self.is_listed = true;
        self.bring_up_to_date();
    }

    /// Takes a server that was just saved, as the backend answered. That is
    /// the newest there is of it: a server at another address has lost what
    /// was found at the old one, and no event says so.
    ///
    /// Saving doesn't connect: until the server has a probe of its own it shows
    /// what was found when it was `tested` before.
    pub fn keep(&mut self, server: Server, tested: Option<(ServerSetup, ServerTest)>) {
        self.record(&server);
        self.tested.remove(&server.id);
        if let Some((setup, ServerTest::Reached(found))) = tested {
            if is_same_place(&setup, &server.setup) {
                self.tested.insert(server.id.clone(), found);
            }
        }
        self.all.retain(|known| known.id != server.id);
        self.all.push(server);
        self.all
            .sort_by_cached_key(|server| server.setup.name.to_lowercase());
        self.bring_up_to_date();
    }

    pub fn remove(&mut self, id: &str) {
        self.states.remove(id);
        self.probes.remove(id);
        self.tested.remove(id);
        self.all.retain(|server| server.id != id);
    }

    /// Asks the question `id` now.
    pub fn open_prompt(&mut self, id: &str) {
        self.opened = Some(id.to_owned());
    }

    /// Drops a question, whose answer is on its way.
    pub fn drop_prompt(&mut self, id: &str) {
        self.prompts.retain(|prompt| prompt.id != id);
        self.forget_opened();
    }

    fn forget_opened(&mut self) {
        let prompts = &self.prompts;
        self.opened
            .take_if(|id| prompts.iter().all(|prompt| prompt.id != *id));
    }

    fn record(&mut self, server: &Server) {
        self.states.insert(server.id.clone(), server.state.clone());
        match &server.probe {
            Some(probe) => self.probes.insert(server.id.clone(), probe.clone()),
            None => self.probes.remove(&server.id),
        };
    }

    /// Has each server say what the socket said of it.
    fn bring_up_to_date(&mut self) {
        for server in &mut self.all {
            let id = &server.id;
            let said = self.states.get(id);
            if let Some(state) = said {
                server.state.clone_from(state);
            }
            if said.is_some() || self.probes.contains_key(id) {
                server.probe = self.probes.get(id).cloned();
            }
            if server.probe.is_none() {
                server.probe = self.tested.get(id).cloned();
            }
        }
    }
}
