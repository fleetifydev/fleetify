//! What stands between a chat and its turn: a sign-in, a server that isn't
//! ready, a session open elsewhere, a conversation being made shorter, and
//! what went wrong.

use std::sync::Arc;

use fleetify_client::protocol::{Compacted, ExternalOpen, LoginKind, RemoteRefusal};

use super::context::{Cx, Effect};
use super::message::{Block, CliLogin, Message, RefusalCard, Role};
use super::send::{Origin, COMPACTION_MARKER, RESUME_MARKER};
use super::state::{Bill, Chat};
use super::transcript::{Compaction, CompactionState, Container, Draft};
use crate::clock;

/// What the chat says of a session that is open elsewhere.
const IN_TERMINAL: &str = "Open in a terminal. Close it there to continue here.";
const IN_BACKGROUND: &str =
    "Running in the background. Stop it from `claude agents` to continue here.";
const UNKNOWN: &str = "Couldn't check whether this session is open in a terminal. Try again.";

/// How long after a sign-in lapsed another try may still be on its way.
const LAPSE_MS: i64 = 30_000;

const SUMMARY_MARKER: &str = "[fleet:compact-summary]";

/// Why a message was refused. A reason of the backend's own comes first, then
/// that it couldn't check: where the session was open last says nothing then.
pub(super) fn refusal(open: &ExternalOpen) -> &str {
    match (&open.reason, open.open, open.held_by.as_deref()) {
        (Some(reason), ..) if !reason.is_empty() => reason,
        (_, None, _) => UNKNOWN,
        (_, _, Some("background")) => IN_BACKGROUND,
        _ => IN_TERMINAL,
    }
}

/// The name of an account, where none is the system's own.
fn account(id: Option<&str>) -> &str {
    id.filter(|id| !id.is_empty()).unwrap_or("system")
}

impl Chat {
    // ── Signing in ──

    /// The agent waits for the user to sign in on the page at `url`.
    pub fn on_auth_required(&mut self, cx: &mut Cx, provider: String, url: String, opened: bool) {
        let id = format!("auth-required-{}", cx.id());
        let card = Block::AuthRequired {
            provider,
            url,
            opened_in_browser: opened,
            session_id: Some(self.id.clone()),
            signed_in: false,
        };
        self.add_card(id, card, cx.now);
    }

    /// The agent answers, so the sign-in it waited for worked.
    pub fn confirm_sign_in(&mut self) {
        let is_card = |block: &Block| matches!(block, Block::AuthRequired { .. });
        let waits = |block: &Block| {
            matches!(
                block,
                Block::AuthRequired {
                    signed_in: false,
                    ..
                }
            )
        };
        // The newest card only: an older one's sign-in may have failed.
        let mut messages = self.shown.messages.iter().rev();
        let newest = messages.find(|message| message.content.iter().any(is_card));
        if newest.is_some_and(|message| message.content.iter().any(waits)) {
            self.change_blocks(true, waits, |block| {
                if let Block::AuthRequired { signed_in, .. } = block {
                    *signed_in = true;
                }
            });
        }
    }

    /// The agent isn't signed in, so its turn didn't run.
    pub fn on_login_required(
        &mut self,
        cx: &mut Cx,
        provider: String,
        detail: Option<String>,
        account_id: Option<String>,
        login_kind: Option<LoginKind>,
    ) {
        let some = |text: Option<String>| text.filter(|text| !text.is_empty());
        self.end_turn(cx.now);
        let detail = some(detail);
        // Signing in and sending again didn't help: once more wouldn't either.
        if std::mem::take(&mut self.sending.login_retried) {
            let detail = detail.map(|detail| format!(" ({detail})"));
            let text = format!(
                "Signing in didn't fix it: the agent still reports it isn't signed in{}. Check \
                 the account in Settings → Providers, then send your message again.",
                detail.unwrap_or_default()
            );
            self.add_error(cx, &text);
            return;
        }
        let waits = |message: &Arc<Message>| {
            message.content.iter().any(|block| {
                matches!(block, Block::CliLogin(card) if card.provider == provider && !card.signed_in)
            })
        };
        if provider.is_empty() || self.shown.messages.iter().any(waits) {
            return;
        }
        let id = format!("cli-login-{}", cx.id());
        let card = Block::CliLogin(CliLogin {
            provider,
            session_id: self.id.clone(),
            account_id: some(account_id),
            detail,
            login_kind,
            signed_in: false,
            resumed: None,
        });
        self.add_card(id, card, cx.now);
    }

    /// The user signed an agent in. If a card here waited for that, the
    /// message it stopped goes out again.
    pub fn on_signed_in(&mut self, cx: &mut Cx, provider: &str, account_id: Option<&str>) {
        let mut cards = self.shown.messages.iter().flat_map(|m| &m.content);
        let waited = cards.any(|block| match block {
            Block::CliLogin(card) => {
                !card.signed_in
                    && card.provider == provider
                    && account(card.account_id.as_deref()) == account(account_id)
            }
            _ => false,
        });
        if !waited {
            return;
        }
        self.change_login(provider, |card| card.signed_in = true);
        let Some(mut message) = self.sending.stopped_by_login.take() else {
            self.change_login(provider, |card| card.resumed = Some(false));
            return;
        };
        self.sending.login_retried = true;
        // The backend has the message already, and doesn't store it again.
        message.text = format!("{RESUME_MARKER}\n{}", message.text);
        self.queue(cx, message, Origin::Again);
    }

    fn change_login(&mut self, provider: &str, change: impl Fn(&mut CliLogin)) {
        self.change_blocks(
            true,
            |block| matches!(block, Block::CliLogin(card) if card.provider == provider),
            |block| {
                if let Block::CliLogin(card) = block {
                    change(card);
                }
            },
        );
    }

    // ── A server ──

    /// The turn on a server didn't start.
    pub fn on_remote_refusal(&mut self, cx: &mut Cx, refusal: RemoteRefusal) {
        self.end_turn(cx.now);
        // One card for one trouble: the newest, under the message that met it.
        let reason = refusal.reason.clone();
        let old = |message: &Arc<Message>| {
            message.content.iter().any(|block| {
                matches!(block, Block::RemoteRefusal(card) if card.reason == reason && !card.ready)
            })
        };
        if self.shown.messages.iter().any(old) {
            self.messages_mut().retain(|message| !old(message));
        }
        let id = format!("remote-refusal-{}", cx.id());
        let card = Block::RemoteRefusal(RefusalCard {
            reason: refusal.reason,
            message: refusal.message,
            actions: refusal.actions,
            connection_id: refusal.connection_id,
            server: refusal.server,
            provider_id: refusal.provider_id,
            session_id: self.id.clone(),
            ready: false,
        });
        self.add_card(id, card, cx.now);
    }

    /// The server was found ready since.
    pub fn refusal_fixed(&mut self, message_id: &str) {
        let at = self.shown.messages.iter().position(|m| m.id == message_id);
        let Some(at) = at else { return };
        let message = Arc::make_mut(&mut self.messages_mut()[at]);
        for block in &mut message.content {
            if let Block::RemoteRefusal(card) = block {
                card.ready = true;
            }
        }
    }

    // ── A session open elsewhere ──

    /// The backend refused a message, for the session is open elsewhere.
    /// Nothing was stored, so it goes back to the composer.
    pub fn on_external_open(&mut self, cx: &mut Cx, open: &ExternalOpen) {
        if let Some(sent) = self.sending.last.take() {
            self.remove_message(&sent.bubble);
            let text = sent.message.text;
            // The user typed no marker.
            let typed = text.strip_prefix(COMPACTION_MARKER).unwrap_or(&text);
            self.shown.draft = Some(Arc::new(Draft {
                text: typed.to_owned(),
                images: sent.message.images,
            }));
        }
        self.end_turn(cx.now);
        self.add_error(cx, refusal(open));
    }

    // ── What went wrong ──

    pub fn on_error(&mut self, cx: &mut Cx, error: &str) {
        // A token that ran out: the next try has a new one. Said again soon
        // after, it is something else, like an agent's own key.
        if error.starts_with("Unauthorized") && self.lapsed.is_none_or(|at| cx.now - at > LAPSE_MS)
        {
            self.lapsed = Some(cx.now);
            self.end_turn(cx.now);
            return;
        }
        self.finish_answer(cx, Bill::default());
        self.end_turn(cx.now);
        let compacts = |c: &Arc<Compaction>| c.state == CompactionState::Running;
        if self.shown.compaction.as_ref().is_some_and(compacts) {
            self.shown.compaction = None;
        }
        // The backend doesn't have the session, not yet or not any more. The
        // list of sessions says so better than an error would.
        if error.to_lowercase().contains("forbidden or not found") {
            self.disconnect(cx);
            return;
        }
        let id = format!("error-{}", cx.id());
        self.add_card(id, Block::of_text(format!("Task failed: {error}")), cx.now);
    }

    // ── A container ──

    pub fn on_container(
        &mut self,
        now: i64,
        step: Option<String>,
        detail: Option<String>,
        pct: Option<f64>,
    ) {
        let step = step.unwrap_or_else(|| "start".to_owned());
        let had = self.shown.container.as_ref();
        // Within a step it only goes forward.
        let so_far = had.filter(|had| had.step == step).map(|had| had.pct);
        let pct = match (so_far, pct) {
            (Some(so_far), Some(pct)) => Some(so_far.unwrap_or(0.0).max(pct)),
            _ => pct,
        };
        self.shown.container = Some(Arc::new(Container {
            step,
            detail: detail.unwrap_or_else(|| "Preparing the container…".to_owned()),
            pct,
            started_at: had.map_or(now, |had| had.started_at),
        }));
    }

    // ── A shorter conversation ──

    pub fn on_compaction(&mut self, now: i64, provider: Option<String>, command: Option<String>) {
        self.shown.compaction = Some(Arc::new(Compaction {
            state: CompactionState::Running,
            provider: provider.unwrap_or_else(|| "claude-code".to_owned()),
            command: command.unwrap_or_else(|| "/compact".to_owned()),
            started_at: now,
            ended_at: None,
            pct: 0.0,
            phase: "prepare".to_owned(),
            pre_chars: None,
            post_chars: None,
            pre_message_count: None,
            compact_at: None,
            model: None,
            trigger: None,
        }));
    }

    pub fn on_compaction_progress(&mut self, pct: f64, phase: String) {
        let Some(compaction) = &mut self.shown.compaction else {
            return;
        };
        if compaction.state == CompactionState::Running {
            let compaction = Arc::make_mut(compaction);
            compaction.pct = compaction.pct.max(pct);
            compaction.phase = phase;
        }
    }

    pub fn on_compacted(&mut self, cx: &mut Cx, done: Compacted) {
        // No turn ran, so none will say it is done.
        self.end_turn(cx.now);
        if let Some(error) = done.error.filter(|error| !error.is_empty()) {
            self.shown.compaction = None;
            self.add_error(cx, &error);
            return;
        }
        // It was of the longer chat.
        self.shown.context = None;
        if let Some(compaction) = &mut self.shown.compaction {
            let compaction = Arc::make_mut(compaction);
            compaction.state = CompactionState::Done;
            compaction.ended_at = Some(cx.now);
            compaction.pre_chars = done.pre_chars;
            compaction.post_chars = done.post_chars;
            compaction.pre_message_count = done.pre_message_count;
            compaction.compact_at.clone_from(&done.compact_at);
            compaction.model = done.model;
            compaction.trigger = done.trigger;
        }
        let bubble = self.compaction_bubble();
        self.remove_message(&bubble);
        let Some(compact_at) = done.compact_at else {
            return;
        };
        let Some(cutoff) = clock::parse(&compact_at) else {
            return;
        };
        // The backend dropped what was said before.
        self.messages_mut()
            .retain(|message| clock::parse(&message.timestamp).is_none_or(|at| at >= cutoff));
        let id = cx.id();
        let command = vec![Block::of_text("/compact")];
        self.add(id, Role::User, command, compact_at);
        let some = |text: Option<String>| text.filter(|text| !text.is_empty());
        if let (Some(summary), Some(id)) = (some(done.summary), some(done.summary_message_id)) {
            let summary = vec![Block::of_text(format!("{SUMMARY_MARKER}\n{summary}"))];
            let at = done.summary_at;
            let at = at.unwrap_or_else(|| clock::text(cutoff + 1));
            self.add(id, Role::Assistant, summary, at);
        }
    }

    /// Lets go of the session: nothing of it is asked for or sent again.
    pub fn disconnect(&mut self, cx: &mut Cx) {
        self.drop_enhance(cx);
        if self.link.followed {
            cx.tell(Effect::Unfollow(self.id.clone()));
        }
        self.link = super::connection::Link::default();
        self.asked.clear();
        self.sending.disconnected();
        self.prompts = super::prompts::Prompts::default();
        self.deadlines.clear();
        self.shown.linked = false;
        self.shown.runtime = None;
    }
}
