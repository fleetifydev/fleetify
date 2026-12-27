//! What waits for the user: whether a tool may run, and an agent's questions.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use fleetify_client::protocol::{
    is_display_only, Answer, Command, PermissionPrompt, QuestionPrompt,
};
use serde_json::{Map, Value};

use super::context::{Cx, Effect};
use super::state::Chat;
use super::transcript::{PermissionRequest, QuestionRequest};
use crate::{js, tool_names};

/// The prompts of a chat.
#[derive(Default)]
pub(super) struct Prompts {
    /// Those behind the one on screen, in the order they came.
    waiting: VecDeque<Waiting>,
    /// What an answer has to name, by the prompt's ID.
    keys: HashMap<String, Key>,
}

struct Waiting {
    prompt: PermissionPrompt,
    from: Asker,
}

struct Key {
    digest: String,
    /// What "Always allow" covers.
    always: Option<String>,
}

/// Who asks whether a tool may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asker {
    /// A CLI agent. Its prompt says what the tool would do.
    Cli,
    /// One of Fleetify's own. It gives the tool and its input.
    Own,
}

impl Prompts {
    fn keep_key(&mut self, id: &str, digest: Option<&String>, always: Option<&String>) {
        if let Some(digest) = digest {
            let key = Key {
                digest: digest.clone(),
                always: always.filter(|key| !key.is_empty()).cloned(),
            };
            self.keys.insert(id.to_owned(), key);
        }
    }
}

impl Chat {
    /// Shows a prompt, or puts it behind the one on screen. One that is there
    /// already takes its own place: a replay sends it again.
    pub fn on_permission(&mut self, cx: &mut Cx, prompt: PermissionPrompt, from: Asker) {
        let shown = self.shown.permission.as_ref();
        if shown.is_none_or(|shown| shown.id == prompt.id) {
            self.drop_waiting(&prompt.id);
            self.show_permission(cx, prompt, from);
            return;
        }
        self.keep_prompt_key(&prompt, from);
        let waiting = &mut self.prompts.waiting;
        let next = Waiting { prompt, from };
        match waiting.iter_mut().find(|w| w.prompt.id == next.prompt.id) {
            Some(had) => *had = next,
            None => waiting.push_back(next),
        }
    }

    fn keep_prompt_key(&mut self, prompt: &PermissionPrompt, from: Asker) {
        let always = prompt.always_key.as_ref().filter(|_| from == Asker::Cli);
        self.prompts
            .keep_key(&prompt.id, prompt.digest.as_ref(), always);
    }

    fn drop_waiting(&mut self, id: &str) {
        self.prompts.waiting.retain(|w| w.prompt.id != id);
    }

    /// Shows the next prompt that waits. Returns whether there was one.
    pub fn show_next_prompt(&mut self, cx: &mut Cx) -> bool {
        match self.prompts.waiting.pop_front() {
            Some(Waiting { prompt, from }) => {
                self.show_permission(cx, prompt, from);
                true
            }
            None => false,
        }
    }

    fn show_permission(&mut self, cx: &mut Cx, prompt: PermissionPrompt, from: Asker) {
        self.keep_prompt_key(&prompt, from);
        let request = match from {
            Asker::Cli => PermissionRequest {
                id: prompt.id,
                tool_name: prompt.tool_name,
                tool_description: prompt.tool_description,
                command: prompt.command.unwrap_or_default(),
                server: prompt.server,
                input: prompt.input,
                can_always_allow: prompt.can_always_allow.unwrap_or(true),
                requested_at: cx.now,
            },
            Asker::Own => self.own_request(cx, prompt),
        };
        self.shown.permission = Some(Arc::new(request));
        cx.tell(Effect::Status(self.id.clone(), "waiting"));
    }

    fn own_request(&self, cx: &Cx, prompt: PermissionPrompt) -> PermissionRequest {
        let input = match prompt.input {
            Value::Null => Value::Object(Map::new()),
            input => input,
        };
        let name = prompt.tool_name;
        // A server's tool reads as the one on this machine. The card says
        // which server.
        let on_server = tool_names::server_tool(&name);
        let server = prompt.server.or_else(|| {
            let attached = cx.world.server(&self.id, on_server?.slug)?;
            Some(attached.server.clone())
        });
        let field = |key: &str| input.get(key).filter(|value| !value.is_null());
        let path = || field("path").map_or_else(|| "?".to_owned(), js::text);
        let content = || field("content").and_then(Value::as_str).unwrap_or_default();
        let command = match on_server.map_or(name.as_str(), |on| on.tool) {
            "run_command" => {
                let command = field("command").and_then(Value::as_str);
                command.unwrap_or_default().to_owned()
            }
            "edit_file" => format!("edit {}", path()),
            "write_file" => format!("write {} ({} bytes)", path(), js::len(content())),
            _ => format!("{name}({input})"),
        };
        let description = tool_names::described(&name, |slug| match &server {
            Some(server) => server.name.clone(),
            None => cx.world.server_name(&self.id, slug),
        });
        PermissionRequest {
            id: prompt.id,
            tool_name: name,
            tool_description: Some(description),
            command,
            server,
            input,
            // It asks once for each call: there is nothing to remember.
            can_always_allow: false,
            requested_at: cx.now,
        }
    }

    pub fn on_questions(&mut self, cx: &mut Cx, prompt: QuestionPrompt) {
        self.prompts
            .keep_key(&prompt.id, prompt.digest.as_ref(), None);
        self.shown.questions = Some(Arc::new(QuestionRequest {
            id: prompt.id,
            questions: prompt.questions,
        }));
        cx.tell(Effect::Status(self.id.clone(), "waiting"));
    }

    /// Takes the permission card off if it is `id`'s. Returns whether it was.
    pub fn close_permission(&mut self, id: &str) -> bool {
        let shown = self.shown.permission.take_if(|shown| shown.id == id);
        shown.is_some()
    }

    fn close_questions(&mut self, id: &str) -> bool {
        let shown = self.shown.questions.take_if(|shown| shown.id == id);
        shown.is_some()
    }

    /// A prompt was answered, here or elsewhere, or closed.
    pub fn on_prompt_resolved(&mut self, cx: &mut Cx, id: &str, cancelled: bool) {
        self.prompts.keys.remove(id);
        self.drop_waiting(id);
        let permission = self.close_permission(id);
        let next = permission && self.show_next_prompt(cx);
        let questions = self.close_questions(id);
        // After a stop no turn goes on: the status stream says what it is.
        if (permission || questions) && !next && !cancelled {
            cx.tell(Effect::Status(self.id.clone(), "running"));
        }
    }

    pub fn close_prompts(&mut self) {
        self.shown.permission = None;
        self.shown.questions = None;
        self.prompts = Prompts::default();
    }

    /// The user's answer to a permission prompt. `message` says why not, to
    /// another backend's agent.
    pub fn answer_permission(
        &mut self,
        cx: &mut Cx,
        id: String,
        approved: bool,
        always: bool,
        message: Option<String>,
    ) {
        let key = self.prompts.keys.remove(&id);
        let (digest, covers) = key.map_or((None, None), |key| (Some(key.digest), key.always));
        self.drop_waiting(&id);
        let closed = self.close_permission(&id);
        if self.shown.permission.is_none() && !(closed && self.show_next_prompt(cx)) {
            cx.tell(Effect::Status(self.id.clone(), "running"));
        }
        let message = message.filter(|_| !approved && is_display_only(&self.id));
        let message = message.map(|message| js::trim(&message).to_owned());
        self.command(
            cx,
            Command::PermissionResponse {
                id,
                approved,
                always,
                digest,
                always_key: covers.filter(|_| approved && always),
                message: message.filter(|message| !message.is_empty()),
            },
        );
    }

    /// The user's answers to an agent's questions, or `None` when they
    /// skipped them.
    pub fn answer_questions(&mut self, cx: &mut Cx, id: String, answers: Option<Vec<Answer>>) {
        let key = self.prompts.keys.remove(&id);
        self.close_questions(&id);
        cx.tell(Effect::Status(self.id.clone(), "running"));
        self.command(
            cx,
            Command::QuestionResponse {
                id,
                answered: answers.is_some(),
                answers: answers.unwrap_or_default(),
                digest: key.map(|key| key.digest),
            },
        );
    }
}
