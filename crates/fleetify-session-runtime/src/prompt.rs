//! Permission prompts: what an agent asks the person, and the answers.
//!
//! A turn describes what its agent wants to do in a [`PromptSpec`], and the
//! session's actor opens it in its [`Prompts`]. A prompt the person has to
//! answer gets an ID and a frame that shows it to them. An answer names that
//! ID and the [`request_digest`] of the request it was given for, and applies
//! only while both match an open prompt: a compare-and-set, so an answer never
//! lands on a request other than the one the person saw.
//!
//! Some prompts are answered without asking: a request whose decision was
//! given before and is remembered by its digest ([`Prompts::remember`]), and
//! any prompt of a tool the person chose to always allow.

use std::collections::HashSet;
use std::fmt;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::command::RejectReason;
use crate::driver::{Port, TurnMsg};
use crate::log::Remembered;

/// What an agent wants to do, as the person is asked about it.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptSpec {
    /// The frame's `type`, such as `"tool_permission_request"`.
    pub wire_type: String,
    /// The prompt's ID when the request comes with one; `None` gets a new UUID.
    pub id: Option<String>,
    /// The tool the agent wants to use, or empty when the request names none.
    pub tool_name: String,
    /// What the frame shows besides its `type`, `id`, `digest` and `tool_name`.
    pub fields: Map<String, Value>,
    /// The request itself, which the digest covers. It is never sent.
    pub subject: Value,
    /// The name an "always allow" approval is kept under: while it is kept,
    /// the prompt is approved without asking. `None` for a prompt that
    /// "always allow" never answers.
    pub auto_key: Option<String>,
}

/// The digest of a request, which an answer names to show what it answers.
///
/// It is the lowercase hex SHA-256 of `wire_type`, `tool_name` and `subject`
/// joined by `\n`, where `subject` is written as JSON with no whitespace and
/// the keys of every object, at every level, sorted by their UTF-8 bytes. So
/// the same request has the same digest whatever order its keys came in.
pub fn request_digest(wire_type: &str, tool_name: &str, subject: &Value) -> String {
    let mut subject_text = String::new();
    write_sorted_json(subject, &mut subject_text);
    let mut hasher = Sha256::new();
    hasher.update(wire_type);
    hasher.update("\n");
    hasher.update(tool_name);
    hasher.update("\n");
    hasher.update(subject_text);
    format!("{:x}", hasher.finalize())
}

/// Writes `value` to `out` as JSON with no whitespace and the keys of every
/// object sorted, whatever order the map keeps them in.
fn write_sorted_json(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_unstable_by_key(|(key, _)| *key);
            out.push('{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_sorted_json(item, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_sorted_json(item, out);
            }
            out.push(']');
        }
        // `Display` writes a scalar as compact JSON, a string quoted and escaped.
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// Hears a prompt's answer once: `Some(answer)`, or `None` when the prompt was
/// cancelled. Called by the prompts' owner, the session's actor, on its own
/// task: it must not block or panic ([`PromptBook::adopt`]).
pub type Resolver = Box<dyn FnOnce(Option<Value>) + Send>;

/// What [`Prompts::open`] did with a prompt.
#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    /// It waits for the person's answer.
    Asked {
        /// The ID an answer names.
        id: String,
        /// The digest of the request, which an answer names too.
        digest: String,
        /// The frame that shows the prompt to the person.
        frame: Value,
    },
    /// It was answered at once, without asking, and its resolver has heard
    /// the answer.
    Auto {
        /// The digest of the request.
        digest: String,
        /// The answer it was given.
        answer: Value,
    },
}

/// A session's open prompts, and what answers its prompts without asking.
///
/// The session's actor owns it and calls it from its own task only, so it is
/// plain and synchronous. A prompt's resolver is called once: by
/// [`open`](Self::open) when it answers without asking, by
/// [`answer`](Self::answer), or with `None` by [`cancel_all`](Self::cancel_all)
/// or when a new prompt takes its ID. Dropping the book drops the resolvers of
/// the prompts still open without calling them, so its owner cancels those
/// first.
#[derive(Default)]
pub struct Prompts {
    /// The prompts waiting for an answer, oldest first.
    open: Vec<OpenPrompt>,
    /// The `auto_key`s an "always allow" approval named.
    always: HashSet<String>,
    /// Decisions given before, oldest first. Each answers one request with its
    /// digest.
    remembered: Vec<Remembered>,
}

/// A prompt waiting for its answer.
struct OpenPrompt {
    id: String,
    digest: String,
    /// The frame that shows it, to show it again ([`Prompts::open_frames`]).
    frame: Value,
    /// Its spec's `auto_key`: the only name an "always allow" answer to it
    /// can keep.
    auto_key: Option<String>,
    resolve: Resolver,
}

impl Prompts {
    /// Opens a prompt for `spec`, whose answer `resolve` hears.
    ///
    /// Two kinds of prompt are answered at once, with no frame, and `resolve`
    /// hears the answer before this returns:
    /// - a request with the digest of a remembered decision
    ///   ([`remember`](Self::remember)) gets that decision, which is then used
    ///   up. This comes first, because the decision was given on this very
    ///   request;
    /// - a prompt whose `auto_key` an "always allow" approval named
    ///   ([`answer`](Self::answer)) gets `{"approved": true, "auto": true}`.
    ///
    /// Any other prompt waits for an answer under `spec.id`, or under a new
    /// UUID when that is `None`. Its frame is `{"type", "id", "digest"}`, then
    /// `"tool_name"` unless it is empty, then `spec.fields`. A field never
    /// replaces one of the frame's own keys, and `spec.subject` is never in the
    /// frame. A prompt still open under the same ID is replaced: its resolver
    /// hears `None`.
    #[must_use = "an asked prompt waits for an answer, so its frame has to reach the person"]
    pub fn open(&mut self, spec: PromptSpec, resolve: Resolver) -> Opened {
        let PromptSpec {
            wire_type,
            id,
            tool_name,
            fields,
            subject,
            auto_key,
        } = spec;
        let digest = request_digest(&wire_type, &tool_name, &subject);
        if let Some(i) = self.remembered.iter().position(|r| r.digest == digest) {
            let answer = self.remembered.remove(i).answer;
            resolve(Some(answer.clone()));
            return Opened::Auto { digest, answer };
        }
        if auto_key
            .as_ref()
            .is_some_and(|key| self.always.contains(key))
        {
            let answer = json!({"approved": true, "auto": true});
            resolve(Some(answer.clone()));
            return Opened::Auto { digest, answer };
        }
        let id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let frame = frame(wire_type, &id, &digest, tool_name, fields);
        if let Some(i) = self.open.iter().position(|p| p.id == id) {
            (self.open.remove(i).resolve)(None);
        }
        self.open.push(OpenPrompt {
            id: id.clone(),
            digest: digest.clone(),
            frame: frame.clone(),
            auto_key,
            resolve,
        });
        Opened::Asked { id, digest, frame }
    }

    /// Answers the open prompt `id` with `answer`, if `digest` is its request's.
    ///
    /// The prompt closes and its resolver hears `answer`. When `answer`
    /// approves (its `approved` is `true`) and names an `always_tool` that is
    /// the prompt's own `auto_key`, later prompts with that `auto_key` are
    /// approved without asking. A name other than the prompt's, or an empty
    /// one, is ignored: "always allow" covers only the tool the person was
    /// shown.
    ///
    /// # Errors
    ///
    /// Nothing changes, and the reason is returned, when:
    /// - no prompt `id` is open: none was opened under it, or it was already
    ///   answered or cancelled ([`RejectReason::UnknownPrompt`]);
    /// - `digest` isn't the digest of the request the prompt shows
    ///   ([`RejectReason::DigestMismatch`]).
    pub fn answer(
        &mut self,
        id: &str,
        digest: &str,
        answer: Value,
        always_tool: Option<&str>,
    ) -> Result<(), RejectReason> {
        let i = self.check(id, digest)?;
        let prompt = self.open.remove(i);
        let approved = answer.get("approved") == Some(&Value::Bool(true));
        let shown = prompt.auto_key.as_deref();
        if let Some(tool) =
            always_tool.filter(|tool| approved && !tool.is_empty() && Some(*tool) == shown)
        {
            self.always.insert(tool.to_owned());
        }
        (prompt.resolve)(Some(answer));
        Ok(())
    }

    /// Whether [`answer`](Self::answer) would take an answer to `id` with
    /// `digest`, without answering: the open prompt's index, or the reason it
    /// would refuse. So a caller can record an answer before it applies it.
    pub(crate) fn check(&self, id: &str, digest: &str) -> Result<usize, RejectReason> {
        let i = self
            .open
            .iter()
            .position(|p| p.id == id)
            .ok_or(RejectReason::UnknownPrompt)?;
        if self.open[i].digest != digest {
            return Err(RejectReason::DigestMismatch);
        }
        Ok(i)
    }

    /// Cancels every open prompt, its resolver hearing `None`, and returns
    /// their IDs, oldest first.
    pub fn cancel_all(&mut self) -> Vec<String> {
        std::mem::take(&mut self.open)
            .into_iter()
            .map(|prompt| {
                (prompt.resolve)(None);
                prompt.id
            })
            .collect()
    }

    /// How many prompts wait for an answer.
    pub fn pending(&self) -> usize {
        self.open.len()
    }

    /// The frames of the prompts waiting for an answer, oldest first: what
    /// [`open`](Self::open) returned for each.
    pub(crate) fn open_frames(&self) -> impl Iterator<Item = &Value> + '_ {
        self.open.iter().map(|prompt| &prompt.frame)
    }

    /// Sets the remembered decisions, replacing those not yet used.
    ///
    /// Each answers the first later prompt whose request has its digest, and
    /// is then used up; of two with the same digest, the older answers first.
    /// Replacing rather than adding means that when the host hands each turn
    /// its own decisions, one a turn left unused never answers in the next.
    pub fn remember(&mut self, decisions: Vec<Remembered>) {
        self.remembered = decisions;
    }
}

impl fmt::Debug for Prompts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let open: Vec<&str> = self.open.iter().map(|p| p.id.as_str()).collect();
        f.debug_struct("Prompts")
            .field("open", &open)
            .field("always", &self.always)
            .field("remembered", &self.remembered.len())
            .finish()
    }
}

/// The frame that shows a waiting prompt to the person.
fn frame(
    wire_type: String,
    id: &str,
    digest: &str,
    tool_name: String,
    fields: Map<String, Value>,
) -> Value {
    let mut frame = Map::new();
    frame.insert("type".into(), Value::String(wire_type));
    frame.insert("id".into(), Value::String(id.to_owned()));
    frame.insert("digest".into(), Value::String(digest.to_owned()));
    if !tool_name.is_empty() {
        frame.insert("tool_name".into(), Value::String(tool_name));
    }
    for (key, value) in fields {
        frame.entry(key).or_insert(value);
    }
    Value::Object(frame)
}

/// The handle a turn holds to put prompts to the person.
///
/// Its prompts are kept by the session's actor, in [`Prompts`]. The book
/// belongs to one turn: once that turn has ended, every prompt it opens is
/// cancelled at once.
#[derive(Clone)]
pub struct PromptBook {
    port: Port,
}

impl PromptBook {
    pub(crate) fn new(port: Port) -> Self {
        Self { port }
    }

    /// Puts `spec` to the person and waits for the answer: `Some(answer)`, or
    /// `None` when the prompt was cancelled (by Interrupt or Stop, by the
    /// turn's end, or because the turn had already ended). A prompt answered
    /// without asking ([`Prompts::open`]) returns at once.
    pub async fn ask(&self, spec: PromptSpec) -> Option<Value> {
        let (tx, rx) = oneshot::channel();
        self.adopt(
            spec,
            Box::new(move |answer| {
                // The asker may have stopped waiting.
                let _ = tx.send(answer);
            }),
        )
        .await;
        rx.await.ok().flatten()
    }

    /// Puts `spec` to the person, and has `resolve` hear the answer instead of
    /// waiting for it: for a prompt whose answer goes to a callback of the
    /// agent's. `resolve` hears `None` at once when the turn has ended.
    ///
    /// `resolve` is called on the session's actor's task, which every command
    /// and frame of the session goes through: it must hand the answer on and
    /// return, never block or panic.
    pub async fn adopt(&self, spec: PromptSpec, resolve: Resolver) {
        self.port.send(TurnMsg::Ask(spec, resolve)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn bash(command: &str) -> PromptSpec {
        let mut fields = serde_json::Map::new();
        fields.insert("command".into(), json!(command));
        PromptSpec {
            wire_type: "tool_permission_request".into(),
            id: None,
            tool_name: "Bash".into(),
            fields,
            subject: json!({"command": command}),
            auto_key: Some("Bash".into()),
        }
    }
    fn catch() -> (Resolver, Arc<Mutex<Vec<Option<Value>>>>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&got);
        (Box::new(move |a| sink.lock().unwrap().push(a)), got)
    }

    #[test]
    fn the_digest_ignores_key_order_and_follows_the_request() {
        let a = request_digest("t", "Bash", &json!({"a":1,"b":{"c":2,"d":3}}));
        let b = request_digest("t", "Bash", &json!({"b":{"d":3,"c":2},"a":1}));
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
        assert_ne!(
            a,
            request_digest("t", "Bash", &json!({"a":1,"b":{"c":2,"d":4}}))
        );
        assert_ne!(
            a,
            request_digest("t", "Edit", &json!({"a":1,"b":{"c":2,"d":3}}))
        );
    }

    #[test]
    fn an_asked_prompt_carries_what_the_dialog_shows() {
        let mut p = Prompts::default();
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, frame } = p.open(bash("ls"), resolve) else {
            panic!("auto")
        };
        assert_eq!(
            frame,
            json!({"type":"tool_permission_request","id":id,"digest":digest,
                                 "tool_name":"Bash","command":"ls"})
        );
        assert_eq!(p.pending(), 1);
    }

    #[test]
    fn an_answer_applies_only_to_the_request_it_was_shown_for() {
        let mut p = Prompts::default();
        let (resolve, got) = catch();
        let Opened::Asked { id, digest, .. } = p.open(bash("rm -rf scratch"), resolve) else {
            panic!()
        };
        let other = request_digest("tool_permission_request", "Bash", &json!({"command":"ls"}));
        assert_eq!(
            p.answer(&id, &other, json!({"approved":true}), None),
            Err(RejectReason::DigestMismatch)
        );
        assert_eq!(p.pending(), 1, "still waiting for its own answer");
        assert_eq!(
            p.answer(&id, &digest, json!({"approved":true}), None),
            Ok(())
        );
        assert_eq!(*got.lock().unwrap(), [Some(json!({"approved":true}))]);
        assert_eq!(
            p.answer(&id, &digest, json!({"approved":true}), None),
            Err(RejectReason::UnknownPrompt)
        );
    }

    #[test]
    fn always_allow_answers_the_next_request_for_that_tool() {
        let mut p = Prompts::default();
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
            panic!()
        };
        p.answer(&id, &digest, json!({"approved":true}), Some("Bash"))
            .unwrap();
        let (resolve, got) = catch();
        assert!(matches!(p.open(bash("pwd"), resolve), Opened::Auto { .. }));
        assert_eq!(
            *got.lock().unwrap(),
            [Some(json!({"approved":true,"auto":true}))]
        );
    }

    #[test]
    fn always_allow_naming_another_tool_than_the_prompts_records_nothing() {
        let edit = |path: &str| PromptSpec {
            tool_name: "Edit".into(),
            subject: json!({"path": path}),
            auto_key: Some("Edit".into()),
            ..bash(path)
        };
        let mut p = Prompts::default();
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
            panic!("auto")
        };
        p.answer(&id, &digest, json!({"approved":true}), Some("Edit"))
            .unwrap();
        let (resolve, _) = catch();
        assert!(
            matches!(p.open(edit("main.rs"), resolve), Opened::Asked { .. }),
            "the person was shown a Bash prompt, not an Edit one"
        );
        let (resolve, _) = catch();
        assert!(matches!(p.open(bash("pwd"), resolve), Opened::Asked { .. }));
    }

    #[test]
    fn a_denial_is_never_remembered_as_always() {
        let mut p = Prompts::default();
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
            panic!()
        };
        p.answer(&id, &digest, json!({"approved":false}), Some("Bash"))
            .unwrap();
        let (resolve, _) = catch();
        assert!(matches!(p.open(bash("pwd"), resolve), Opened::Asked { .. }));
    }

    #[test]
    fn cancelling_resolves_every_waiting_prompt_with_none() {
        let mut p = Prompts::default();
        let (resolve, got) = catch();
        let Opened::Asked { id, .. } = p.open(bash("ls"), resolve) else {
            panic!()
        };
        assert_eq!(p.cancel_all(), [id]);
        assert_eq!(*got.lock().unwrap(), [None]);
        assert_eq!(p.pending(), 0);
    }

    #[test]
    fn a_remembered_decision_is_applied_once_to_the_same_request_only() {
        let mut p = Prompts::default();
        let digest = request_digest(
            "tool_permission_request",
            "Bash",
            &json!({"command":"make"}),
        );
        p.remember(vec![Remembered {
            digest,
            answer: json!({"approved":true}),
        }]);
        let (resolve, _) = catch();
        assert!(
            matches!(p.open(bash("make install"), resolve), Opened::Asked { .. }),
            "a different request asks"
        );
        let (resolve, got) = catch();
        assert!(matches!(p.open(bash("make"), resolve), Opened::Auto { .. }));
        assert_eq!(*got.lock().unwrap(), [Some(json!({"approved":true}))]);
        let (resolve, _) = catch();
        assert!(
            matches!(p.open(bash("make"), resolve), Opened::Asked { .. }),
            "used up"
        );
    }

    #[test]
    fn the_digest_is_the_sha256_of_the_type_the_tool_and_the_sorted_subject() {
        // printf 't\nBash\n{"a":"x","b":[{"c":2,"d":1}]}' | sha256sum
        let digest = request_digest("t", "Bash", &json!({"b":[{"d":1,"c":2}],"a":"x"}));
        assert_eq!(
            digest,
            "f11e7405c2dd0ff8d226b087a9b809de7082aa136f81289920ca78c65f3da142"
        );
    }

    #[test]
    fn a_field_never_replaces_the_frames_own_keys() {
        let mut p = Prompts::default();
        let mut spec = bash("ls");
        for key in ["type", "id", "digest", "tool_name"] {
            spec.fields.insert(key.into(), json!("from the request"));
        }
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, frame } = p.open(spec, resolve) else {
            panic!("auto")
        };
        assert_eq!(
            frame,
            json!({"type":"tool_permission_request","id":id,"digest":digest,
                                 "tool_name":"Bash","command":"ls"})
        );
    }

    #[test]
    fn a_request_with_its_own_id_is_shown_under_it_and_replaces_one_still_open() {
        let question = |text: &str| {
            let mut fields = serde_json::Map::new();
            fields.insert("question".into(), json!(text));
            PromptSpec {
                wire_type: "ask_user_question".into(),
                id: Some("q1".into()),
                tool_name: String::new(),
                fields,
                subject: json!({"question": text}),
                auto_key: None,
            }
        };
        let mut p = Prompts::default();
        let (first, got_first) = catch();
        let Opened::Asked { id, digest, frame } = p.open(question("Which one?"), first) else {
            panic!("auto")
        };
        assert_eq!(id, "q1");
        assert_eq!(
            frame,
            json!({"type":"ask_user_question","id":"q1","digest":digest,"question":"Which one?"}),
            "no tool_name without a tool"
        );
        let (second, got_second) = catch();
        let Opened::Asked { digest: newer, .. } = p.open(question("Which two?"), second) else {
            panic!("auto")
        };
        assert_eq!(
            *got_first.lock().unwrap(),
            [None],
            "the first was cancelled"
        );
        assert_eq!(p.pending(), 1);
        assert_eq!(
            p.answer("q1", &digest, json!({"answer":1}), None),
            Err(RejectReason::DigestMismatch)
        );
        assert_eq!(p.answer("q1", &newer, json!({"answer":2}), None), Ok(()));
        assert_eq!(*got_second.lock().unwrap(), [Some(json!({"answer":2}))]);
    }

    #[test]
    fn remembering_again_replaces_the_decisions_not_yet_used() {
        let mut p = Prompts::default();
        let make = request_digest(
            "tool_permission_request",
            "Bash",
            &json!({"command":"make"}),
        );
        let test = request_digest(
            "tool_permission_request",
            "Bash",
            &json!({"command":"make test"}),
        );
        p.remember(vec![Remembered {
            digest: make,
            answer: json!({"approved":true}),
        }]);
        p.remember(vec![Remembered {
            digest: test.clone(),
            answer: json!({"approved":false}),
        }]);
        let (resolve, _) = catch();
        assert!(
            matches!(p.open(bash("make"), resolve), Opened::Asked { .. }),
            "the first set was replaced"
        );
        let (resolve, got) = catch();
        assert_eq!(
            p.open(bash("make test"), resolve),
            Opened::Auto {
                digest: test,
                answer: json!({"approved":false})
            }
        );
        assert_eq!(*got.lock().unwrap(), [Some(json!({"approved":false}))]);
    }

    #[test]
    fn a_remembered_decision_comes_before_always_allow() {
        let mut p = Prompts::default();
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
            panic!("auto")
        };
        p.answer(&id, &digest, json!({"approved":true}), Some("Bash"))
            .unwrap();
        let rm = request_digest(
            "tool_permission_request",
            "Bash",
            &json!({"command":"rm -rf scratch"}),
        );
        p.remember(vec![Remembered {
            digest: rm.clone(),
            answer: json!({"approved":false}),
        }]);
        let (resolve, _) = catch();
        assert_eq!(
            p.open(bash("rm -rf scratch"), resolve),
            Opened::Auto {
                digest: rm.clone(),
                answer: json!({"approved":false})
            },
            "the decision on this very request"
        );
        let (resolve, _) = catch();
        assert_eq!(
            p.open(bash("rm -rf scratch"), resolve),
            Opened::Auto {
                digest: rm,
                answer: json!({"approved":true,"auto":true})
            },
            "then always allow"
        );
    }

    #[test]
    fn always_allow_with_no_tool_name_is_not_kept() {
        let mut p = Prompts::default();
        let (resolve, _) = catch();
        let Opened::Asked { id, digest, .. } = p.open(bash("ls"), resolve) else {
            panic!("auto")
        };
        p.answer(&id, &digest, json!({"approved":true}), Some(""))
            .unwrap();
        let unnamed = PromptSpec {
            auto_key: Some(String::new()),
            ..bash("pwd")
        };
        let (resolve, _) = catch();
        assert!(matches!(p.open(unnamed, resolve), Opened::Asked { .. }));
    }
}
