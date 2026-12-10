//! The questions ssh asks while it connects (trust a host key, a password, a
//! key passphrase), put to the user. The connection manager issues a token
//! for each ssh run; ssh runs Fleetify's askpass program
//! ([`super::askpass`]), which posts the question and the token to the
//! backend; [`PromptBroker::ask`] announces it as a [`RemoteEvent`] and waits
//! for the UI's [`PromptBroker::answer`]. Answers are never logged or
//! written anywhere. One kind is kept in memory: the key passphrase of a
//! connection without a master (Windows), where every command signs in again,
//! until that connection ends ([`PromptBroker::forget_answers`]).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use parking_lot::Mutex;
use regex::Regex;
use serde::Serialize;
use tokio::sync::{broadcast, oneshot};
use zeroize::Zeroizing;

use super::state::RemoteEvent;

/// How long a prompt waits for the user before it counts as cancelled.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(300);

/// What ssh is asking for, read from its prompt text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PromptKind {
    /// Whether to trust a server's host key on first contact.
    HostKey {
        fingerprint: Option<String>,
    },
    /// A private key's passphrase.
    Passphrase,
    Password,
    /// Anything else (a 2FA code, a keyboard-interactive question), shown
    /// as is.
    Other,
}

/// A host key fingerprint as OpenSSH prints it.
static FINGERPRINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"SHA256:[A-Za-z0-9+/=]+").expect("valid regex"));

/// What ssh's prompt `text` asks for, ignoring case.
pub fn classify_prompt(text: &str) -> PromptKind {
    let lower = text.to_ascii_lowercase();
    if lower.contains("authenticity of host") || lower.contains("(yes/no") {
        PromptKind::HostKey {
            fingerprint: FINGERPRINT.find(text).map(|m| m.as_str().to_owned()),
        }
    } else if lower.trim_start().starts_with("enter passphrase") {
        PromptKind::Passphrase
    } else if lower.contains("password") {
        // Before a bare "passphrase": a user or a host may be called that.
        PromptKind::Password
    } else if lower.contains("passphrase") {
        PromptKind::Passphrase
    } else {
        PromptKind::Other
    }
}

/// A question waiting for the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromptRequest {
    pub id: String,
    /// The saved connection whose ssh run asks.
    pub connection_id: String,
    pub kind: PromptKind,
    /// ssh's prompt, verbatim.
    pub text: String,
    /// Whether the user started the connect, so the dialog opens at once.
    /// A background reconnect only shows a notice.
    pub interactive: bool,
    /// Whether it comes from a connection without a master (Windows), which
    /// can't keep a password sign-in open: every command signs in again.
    pub direct: bool,
}

/// Why [`PromptBroker::ask`] refused a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AskError {
    /// No live token matches: never issued, or its ssh run is over.
    #[error("unknown askpass token")]
    UnknownToken,
}

/// Hands ssh's questions to the user and their answers back.
pub struct PromptBroker {
    shared: Arc<Shared>,
}

struct Shared {
    events: broadcast::Sender<RemoteEvent>,
    /// How long a prompt waits for the user.
    timeout: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    tokens: HashMap<String, TokenInfo>,
    /// Oldest first.
    waiting: Vec<Waiting>,
    /// The key passphrases the user typed for connections without a master,
    /// by connection and ssh's prompt (which names the key): there every
    /// command signs in again, and one answer serves them all until the
    /// connection ends. Only in memory, wiped as they drop.
    remembered: HashMap<(String, String), Zeroizing<String>>,
}

struct TokenInfo {
    connection_id: String,
    interactive: bool,
    direct: bool,
    /// Why a question under it went unanswered, once one did.
    unanswered: Option<Unanswered>,
    /// The passphrase prompt its run was given an answer to: asked again,
    /// that answer was wrong.
    answered: Option<String>,
    /// Its connection ended while it lived: what it is told isn't kept.
    over: bool,
}

/// Why a question went unanswered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unanswered {
    /// The user turned it down.
    Cancelled,
    /// It waited too long for the user.
    TimedOut,
}

struct Waiting {
    request: PromptRequest,
    token: String,
    reply: oneshot::Sender<Option<String>>,
}

impl PromptBroker {
    /// Prompts go out as [`RemoteEvent::Prompt`] and
    /// [`RemoteEvent::PromptClosed`] on `events`, and wait
    /// [`PROMPT_TIMEOUT`] for the user.
    pub fn new(events: broadcast::Sender<RemoteEvent>) -> Self {
        Self::with_timeout(events, PROMPT_TIMEOUT)
    }

    /// [`new`](Self::new), with prompts that wait `timeout` for the user.
    pub fn with_timeout(events: broadcast::Sender<RemoteEvent>, timeout: Duration) -> Self {
        Self {
            shared: Arc::new(Shared {
                events,
                timeout,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// A token for one ssh run of `connection_id`, for
    /// `FLEETIFY_ASKPASS_TOKEN`. `interactive`: the user started the
    /// connect.
    pub fn issue_token(&self, connection_id: &str, interactive: bool) -> TokenGuard {
        self.issue_token_for(connection_id, interactive, false)
    }

    /// [`issue_token`](Self::issue_token) for a run that is `direct`: on a
    /// connection without a master, whose prompts say so
    /// ([`PromptRequest::direct`]).
    pub fn issue_token_for(
        &self,
        connection_id: &str,
        interactive: bool,
        direct: bool,
    ) -> TokenGuard {
        let token = random_token();
        self.shared.state.lock().tokens.insert(
            token.clone(),
            TokenInfo {
                connection_id: connection_id.to_owned(),
                interactive,
                direct,
                unanswered: None,
                answered: None,
                over: false,
            },
        );
        TokenGuard {
            token,
            shared: Arc::clone(&self.shared),
        }
    }

    /// Puts `text` to the user for the ssh run holding `token`, and waits
    /// for the answer: `None` when the user cancelled, the prompt waited
    /// [`PROMPT_TIMEOUT`], or the token dropped. Once a question under the
    /// token went unanswered, the rest get `None` at once, unasked: ssh asks
    /// a turned-down password again straight away, and the connection
    /// manager is about to stop it.
    ///
    /// On a connection without a master, a key passphrase the user typed
    /// answers the same prompt (the same key) again, unasked, until the
    /// connection ends; asked again under one token, it was wrong and goes.
    pub async fn ask(&self, token: &str, text: &str) -> Result<Option<String>, AskError> {
        let (reply, mut answered) = oneshot::channel();
        let kind = classify_prompt(text);
        let mut remember = None;
        let id = {
            let mut state = self.shared.state.lock();
            let info = state.tokens.get(token).ok_or(AskError::UnknownToken)?;
            if info.unanswered.is_some() {
                return Ok(None);
            }
            let (connection_id, interactive, direct) =
                (info.connection_id.clone(), info.interactive, info.direct);
            if direct && kind == PromptKind::Passphrase {
                let asked_again = info.answered.as_deref() == Some(text);
                let key = (connection_id.clone(), text.to_owned());
                if asked_again {
                    state.remembered.remove(&key);
                } else if let Some(answer) = state.remembered.get(&key).map(|a| a.to_string()) {
                    if let Some(info) = state.tokens.get_mut(token) {
                        info.answered = Some(text.to_owned());
                    }
                    return Ok(Some(answer));
                }
                remember = Some(key);
            }
            let request = PromptRequest {
                id: uuid::Uuid::new_v4().to_string(),
                connection_id,
                kind,
                text: text.to_owned(),
                interactive,
                direct,
            };
            let id = request.id.clone();
            // Events go out under the lock, in the order the prompts change.
            let _ = self.shared.events.send(RemoteEvent::Prompt {
                prompt: request.clone(),
            });
            state.waiting.push(Waiting {
                request,
                token: token.to_owned(),
                reply,
            });
            id
        };
        let _close = CloseIfAbandoned {
            shared: &self.shared,
            id: &id,
        };
        let answer = match tokio::time::timeout(self.shared.timeout, &mut answered).await {
            Ok(received) => received.ok().flatten(),
            Err(_elapsed) => {
                if self.shared.resolve(&id, None, Some(Unanswered::TimedOut)) {
                    None
                } else {
                    // Resolved just as the timeout fired: its answer is
                    // already sent.
                    answered.try_recv().ok().flatten()
                }
            }
        };
        if let (Some(key), Some(answer)) = (remember, &answer) {
            let mut guard = self.shared.state.lock();
            let state = &mut *guard;
            // Only while its run lives: a connection that ended meanwhile
            // has forgotten its answers, and this one isn't proven.
            if let Some(info) = state.tokens.get_mut(token).filter(|info| !info.over) {
                info.answered = Some(key.1.clone());
                state.remembered.insert(key, Zeroizing::new(answer.clone()));
            }
        }
        Ok(answer)
    }

    /// Wipes the passphrases kept for `connection_id`: it ended. A question
    /// its ssh runs still have open keeps nothing when it is answered.
    pub fn forget_answers(&self, connection_id: &str) {
        let mut guard = self.shared.state.lock();
        let state = &mut *guard;
        state.remembered.retain(|(id, _), _| id != connection_id);
        for info in state.tokens.values_mut() {
            info.over |= info.connection_id == connection_id;
        }
    }

    /// Answers prompt `prompt_id`; `None` cancels it. Whether it was
    /// waiting.
    pub fn answer(&self, prompt_id: &str, answer: Option<String>) -> bool {
        self.shared
            .resolve(prompt_id, answer, Some(Unanswered::Cancelled))
    }

    /// The prompts waiting for the user, oldest first.
    pub fn pending(&self) -> Vec<PromptRequest> {
        let state = self.shared.state.lock();
        state.waiting.iter().map(|w| w.request.clone()).collect()
    }

    /// The oldest prompt waiting under `token`.
    pub fn pending_for(&self, token: &str) -> Option<PromptRequest> {
        let state = self.shared.state.lock();
        state
            .waiting
            .iter()
            .find(|w| w.token == token)
            .map(|w| w.request.clone())
    }
}

impl Shared {
    /// Takes prompt `id` off the waiting list, gives its asker `answer` and
    /// announces it closed. With `why`, a `None` answer marks its token
    /// unanswered, for that reason. Whether it was waiting.
    fn resolve(&self, id: &str, answer: Option<String>, why: Option<Unanswered>) -> bool {
        let mut state = self.state.lock();
        let Some(i) = state.waiting.iter().position(|w| w.request.id == id) else {
            return false;
        };
        let waiting = state.waiting.remove(i);
        if let (None, Some(why)) = (&answer, why) {
            if let Some(info) = state.tokens.get_mut(&waiting.token) {
                info.unanswered.get_or_insert(why);
            }
        }
        // Sent under the lock: an asker that finds its prompt gone after a
        // timeout has its answer waiting.
        let _ = waiting.reply.send(answer);
        let _ = self.events.send(RemoteEvent::PromptClosed {
            id: waiting.request.id,
        });
        true
    }
}

/// Closes an [`ask`](PromptBroker::ask)'s prompt if the ask is dropped
/// before it resolves (the askpass program went away). A no-op once it
/// resolved.
struct CloseIfAbandoned<'a> {
    shared: &'a Shared,
    id: &'a str,
}

impl Drop for CloseIfAbandoned<'_> {
    fn drop(&mut self) {
        self.shared.resolve(self.id, None, None);
    }
}

/// A live askpass token. ssh can ask questions under it until it drops or
/// one goes unanswered; dropping it closes the ones still waiting,
/// unanswered.
pub struct TokenGuard {
    /// The value for `FLEETIFY_ASKPASS_TOKEN`.
    pub token: String,
    shared: Arc<Shared>,
}

impl TokenGuard {
    /// Whether a question under this token went unanswered: the user
    /// cancelled it or it waited too long ([`PROMPT_TIMEOUT`]).
    pub fn cancelled(&self) -> bool {
        self.unanswered().is_some()
    }

    /// Whether the question that went unanswered waited too long, rather
    /// than being turned down.
    pub fn timed_out(&self) -> bool {
        self.unanswered() == Some(Unanswered::TimedOut)
    }

    fn unanswered(&self) -> Option<Unanswered> {
        let state = self.shared.state.lock();
        state.tokens.get(&self.token).and_then(|t| t.unanswered)
    }
}

impl Drop for TokenGuard {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock();
        state.tokens.remove(&self.token);
        let (closed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.waiting)
            .into_iter()
            .partition(|w| w.token == self.token);
        state.waiting = kept;
        for waiting in closed {
            let _ = waiting.reply.send(None);
            let _ = self.shared.events.send(RemoteEvent::PromptClosed {
                id: waiting.request.id,
            });
        }
    }
}

/// 32 random bytes as 64 hex characters. The askpass route trusts the token
/// alone, so it has to be unguessable.
fn random_token() -> String {
    use rand::Rng;
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().fold(String::with_capacity(64), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::LogCapture;
    use tokio::task::JoinHandle;

    #[test]
    fn prompts_are_classified_from_openssh_text() {
        let hk = "The authenticity of host 'staging (10.0.0.5)' can't be established.\nED25519 key fingerprint is SHA256:Ab+c/9=.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(
            classify_prompt(hk),
            PromptKind::HostKey {
                fingerprint: Some("SHA256:Ab+c/9=".into())
            }
        );
        assert_eq!(
            classify_prompt("Enter passphrase for key '/home/me/.ssh/id_ed25519': "),
            PromptKind::Passphrase
        );
        assert_eq!(
            classify_prompt("ubuntu@10.0.0.5's password: "),
            PromptKind::Password
        );
        assert_eq!(classify_prompt("Verification code: "), PromptKind::Other);
    }

    #[test]
    fn classification_ignores_case_and_a_missing_fingerprint() {
        // PAM's keyboard-interactive prompt.
        assert_eq!(classify_prompt("Password: "), PromptKind::Password);
        assert_eq!(
            classify_prompt("Are you sure you want to continue connecting (yes/no)? "),
            PromptKind::HostKey { fingerprint: None }
        );
    }

    fn broker() -> (Arc<PromptBroker>, broadcast::Receiver<RemoteEvent>) {
        let (tx, rx) = broadcast::channel(16);
        (Arc::new(PromptBroker::new(tx)), rx)
    }

    fn spawn_ask(
        broker: &Arc<PromptBroker>,
        token: &str,
        text: &str,
    ) -> JoinHandle<Result<Option<String>, AskError>> {
        let (broker, token, text) = (Arc::clone(broker), token.to_owned(), text.to_owned());
        tokio::spawn(async move { broker.ask(&token, &text).await })
    }

    async fn next_prompt(rx: &mut broadcast::Receiver<RemoteEvent>) -> PromptRequest {
        match rx.recv().await.unwrap() {
            RemoteEvent::Prompt { prompt } => prompt,
            other => panic!("expected a prompt, got {other:?}"),
        }
    }

    async fn next_closed(rx: &mut broadcast::Receiver<RemoteEvent>) -> String {
        match rx.recv().await.unwrap() {
            RemoteEvent::PromptClosed { id } => id,
            other => panic!("expected a closed prompt, got {other:?}"),
        }
    }

    #[test]
    fn tokens_are_64_random_hex_characters() {
        let (broker, _rx) = broker();
        let a = broker.issue_token("c1", true);
        let b = broker.issue_token("c1", true);
        assert_eq!(a.token.len(), 64);
        assert!(
            a.token.bytes().all(|c| c.is_ascii_hexdigit()),
            "{}",
            a.token
        );
        assert_ne!(a.token, b.token);
    }

    #[tokio::test]
    async fn an_answered_prompt_reaches_the_asker_and_is_announced() {
        let logs = LogCapture::start();
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let ask = spawn_ask(&broker, &guard.token, "pw: ");

        let prompt = next_prompt(&mut rx).await;
        assert_eq!(prompt.connection_id, "c1");
        assert!(prompt.interactive);
        assert_eq!(prompt.kind, PromptKind::Other);
        assert_eq!(prompt.text, "pw: ");
        assert_eq!(broker.pending(), vec![prompt.clone()]);

        assert!(broker.answer(&prompt.id, Some("hunter2".into())));
        assert_eq!(ask.await.unwrap(), Ok(Some("hunter2".into())));
        assert_eq!(next_closed(&mut rx).await, prompt.id);
        assert!(broker.pending().is_empty());
        assert!(!guard.cancelled());
        assert!(
            !broker.answer(&prompt.id, Some("again".into())),
            "a closed prompt took a second answer"
        );

        let logs = logs.text();
        assert!(!logs.contains("hunter2"), "the answer was logged: {logs}");
        assert!(!logs.contains(&guard.token), "the token was logged: {logs}");
    }

    #[tokio::test]
    async fn a_background_connect_asks_without_a_dialog() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c2", false);
        let ask = spawn_ask(&broker, &guard.token, "Password: ");
        let prompt = next_prompt(&mut rx).await;
        assert_eq!(prompt.connection_id, "c2");
        assert!(!prompt.interactive);
        assert_eq!(prompt.kind, PromptKind::Password);
        broker.answer(&prompt.id, Some("pw".into()));
        assert_eq!(ask.await.unwrap(), Ok(Some("pw".into())));
    }

    #[tokio::test]
    async fn a_prompt_says_whether_its_run_has_no_master() {
        let (broker, mut rx) = broker();
        for direct in [false, true] {
            let guard = broker.issue_token_for("c1", true, direct);
            let ask = spawn_ask(&broker, &guard.token, "Password: ");
            let prompt = next_prompt(&mut rx).await;
            assert_eq!(prompt.direct, direct);
            broker.answer(&prompt.id, Some("pw".into()));
            ask.await.unwrap().unwrap();
            next_closed(&mut rx).await;
        }
        // A plain token's run has a master.
        let guard = broker.issue_token("c1", true);
        let _ask = spawn_ask(&broker, &guard.token, "Password: ");
        assert!(!next_prompt(&mut rx).await.direct);
    }

    #[tokio::test]
    async fn dropping_the_token_cancels_its_prompts_and_unknown_tokens_are_refused() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let token = guard.token.clone();
        let ask = spawn_ask(&broker, &token, "pw: ");
        let prompt = next_prompt(&mut rx).await;

        drop(guard);
        assert_eq!(ask.await.unwrap(), Ok(None));
        assert_eq!(next_closed(&mut rx).await, prompt.id);
        assert!(broker.pending().is_empty());

        assert_eq!(
            broker.ask(&token, "pw: ").await,
            Err(AskError::UnknownToken)
        );
        assert_eq!(
            broker.ask("nope", "pw: ").await,
            Err(AskError::UnknownToken)
        );
        assert!(rx.try_recv().is_err(), "a refused question was announced");
    }

    #[tokio::test]
    async fn a_cancelled_prompt_marks_its_token_cancelled() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let ask = spawn_ask(&broker, &guard.token, "pw: ");
        let prompt = next_prompt(&mut rx).await;

        assert!(broker.answer(&prompt.id, None));
        assert_eq!(ask.await.unwrap(), Ok(None));
        assert_eq!(next_closed(&mut rx).await, prompt.id);
        assert!(guard.cancelled());
        assert!(!guard.timed_out(), "turned down, not timed out");
    }

    #[tokio::test]
    async fn a_turned_down_token_asks_no_more() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let ask = spawn_ask(&broker, &guard.token, "pw: ");
        let prompt = next_prompt(&mut rx).await;
        broker.answer(&prompt.id, None);
        assert_eq!(ask.await.unwrap(), Ok(None));
        assert_eq!(next_closed(&mut rx).await, prompt.id);

        // ssh asks a turned-down password again at once: no second dialog.
        let again = tokio::time::timeout(Duration::from_secs(1), broker.ask(&guard.token, "pw: "));
        assert_eq!(again.await, Ok(Ok(None)), "it asked again");
        assert!(broker.pending().is_empty());
        assert!(rx.try_recv().is_err(), "the repeat was announced");
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_prompt_times_out_as_cancelled() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let ask = spawn_ask(&broker, &guard.token, "pw: ");
        let prompt = next_prompt(&mut rx).await;

        tokio::time::advance(PROMPT_TIMEOUT - Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        assert!(
            !ask.is_finished(),
            "the prompt closed before PROMPT_TIMEOUT"
        );
        assert!(!guard.cancelled());

        assert_eq!(ask.await.unwrap(), Ok(None));
        assert_eq!(next_closed(&mut rx).await, prompt.id);
        assert!(broker.pending().is_empty());
        assert!(guard.cancelled());
        assert!(guard.timed_out(), "the token doesn't say why");
    }

    #[tokio::test(start_paused = true)]
    async fn a_broker_can_wait_less_long() {
        let (tx, mut rx) = broadcast::channel(16);
        let broker = Arc::new(PromptBroker::with_timeout(tx, Duration::from_secs(2)));
        let guard = broker.issue_token("c1", false);
        let ask = spawn_ask(&broker, &guard.token, "pw: ");
        next_prompt(&mut rx).await;
        tokio::time::advance(Duration::from_secs(3)).await;
        assert_eq!(ask.await.unwrap(), Ok(None));
        assert!(guard.timed_out());
    }

    #[tokio::test]
    async fn a_token_carries_prompts_in_turn_and_pending_for_shows_the_oldest() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let other = broker.issue_token("c2", true);
        assert_eq!(broker.pending_for(&guard.token), None);

        let first = spawn_ask(&broker, &guard.token, "Enter passphrase for key: ");
        let passphrase = next_prompt(&mut rx).await;
        let second = spawn_ask(&broker, &guard.token, "ubuntu@h's password: ");
        let password = next_prompt(&mut rx).await;
        assert_eq!(broker.pending_for(&guard.token), Some(passphrase.clone()));
        assert_eq!(broker.pending_for(&other.token), None);

        broker.answer(&passphrase.id, Some("p1".into()));
        assert_eq!(first.await.unwrap(), Ok(Some("p1".into())));
        assert_eq!(broker.pending_for(&guard.token), Some(password.clone()));

        broker.answer(&password.id, Some("p2".into()));
        assert_eq!(second.await.unwrap(), Ok(Some("p2".into())));
        assert_eq!(broker.pending_for(&guard.token), None);
        assert!(!guard.cancelled());
    }

    #[tokio::test]
    async fn a_question_whose_asker_went_away_closes() {
        let (broker, mut rx) = broker();
        let guard = broker.issue_token("c1", true);
        let ask = spawn_ask(&broker, &guard.token, "pw: ");
        let prompt = next_prompt(&mut rx).await;

        // The askpass program's request was dropped (ssh exited).
        ask.abort();
        assert!(ask.await.unwrap_err().is_cancelled());
        assert_eq!(next_closed(&mut rx).await, prompt.id);
        assert!(broker.pending().is_empty());
        assert!(!guard.cancelled(), "nobody cancelled it");
    }
}
