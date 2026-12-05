//! The prompt seam: how a driver asks its host about an approval, and how it
//! reports an agent's attempt to change its own permissions.
//!
//! A driver hands every approval the agent asks for to the host's
//! [`PromptHost`], through a [`Prompter`], and applies the answer: allow,
//! allow with an updated input, or deny with a message. The [`Prompter`]
//! fails closed: no host, a host error, a host that panics or drops the
//! request, and a timeout all answer deny.
//!
//! The permission mode and the approval policy are fixed by whoever starts
//! the agent. A driver never changes them, on its own initiative or the
//! agent's. Where a protocol lets the agent ask for another mode or policy,
//! or for wider permissions than one request needs, the driver reports it as
//! a [`ModeChange`] and leaves the decision to the host; the answers it sends
//! never apply one.
//!
//! A [`PromptRequest`] carries the agent's own tool name and input, which a
//! host can keep as the request it shows and digest, and the agent's id for
//! the request, when it has one.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

/// Which protocol a prompt or report came over, so a host reads its tool
/// name and input in that protocol's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptProtocol {
    /// Claude Code: a tool name and that tool's input.
    ClaudeCode,
    /// Codex: an approval method and its params.
    Codex,
}

/// One approval an agent asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptRequest {
    pub protocol: PromptProtocol,
    /// The agent's own id for the request, when it gives one: Claude Code's
    /// `tool_use_id`, Codex's `approvalId`, else its `itemId` or `callId`.
    /// Unique within one agent process only.
    pub agent_request_id: Option<String>,
    /// Claude Code: the tool. Codex: the approval method.
    pub tool_name: String,
    /// Claude Code: the tool's input. Codex: the approval's params. The
    /// request itself, whole, as the agent sent it.
    pub input: Value,
    /// What the person is shown, in a line or a few: the command, the path,
    /// or the input when nothing narrower says what the request does.
    pub summary: String,
}

/// The host's answer to a [`PromptRequest`].
#[derive(Debug, Clone, PartialEq)]
pub enum PromptAnswer {
    /// Run it. `updated_input`, when given, replaces the input the agent
    /// asked with; a protocol that can't carry a changed input refuses an
    /// answer that changes it.
    Allow { updated_input: Option<Value> },
    /// Don't run it. `message`, when given, tells the agent why, where the
    /// protocol carries one.
    Deny { message: Option<String> },
}

impl PromptAnswer {
    /// Allow, with the input the agent asked with.
    pub fn allow() -> Self {
        PromptAnswer::Allow {
            updated_input: None,
        }
    }

    /// Deny, telling the agent `message`.
    pub fn deny(message: impl Into<String>) -> Self {
        PromptAnswer::Deny {
            message: Some(message.into()),
        }
    }

    pub fn is_allow(&self) -> bool {
        matches!(self, PromptAnswer::Allow { .. })
    }
}

/// An agent's attempt to change its permission mode or approval policy, or
/// to widen what it may do beyond one request. The driver applied nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct ModeChange {
    pub protocol: PromptProtocol,
    /// What the agent asked for, in its protocol's words, when it names one
    /// (a folder it wants write access to, a mode).
    pub requested: Option<String>,
    /// Where the attempt showed: the method or field that carried it, such
    /// as `item/permissions/requestApproval`, `additionalPermissions`,
    /// `grantRoot` or a `proposed…` amendment.
    pub via: String,
    /// The protocol's own words for it, whole.
    pub detail: Value,
}

/// The host side of the prompt seam.
#[async_trait]
pub trait PromptHost: Send + Sync {
    /// Decides one request. An error denies it. The future is dropped,
    /// unanswered, once the driver can no longer use the answer (a timeout
    /// passed, or the ask itself was dropped): a host that shows the request
    /// should withdraw it then.
    async fn ask(&self, request: PromptRequest) -> anyhow::Result<PromptAnswer>;

    /// Hears an attempt to change the agent's mode or policy. The decision,
    /// such as ending the turn, is the host's. It must not block. If it
    /// panics, the request that carried the change is denied.
    fn mode_change(&self, change: ModeChange);
}

/// What the agent is told when its request is denied for want of an answer.
const NO_ANSWER: &str = "The request was not approved.";

/// Ends the host's task for a request when the ask waiting on it ends:
/// dropping a task's handle alone would leave the host deciding.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A driver's handle on its host's [`PromptHost`]: it fails every prompt
/// closed.
#[derive(Clone, Default)]
pub struct Prompter {
    host: Option<Arc<dyn PromptHost>>,
    timeout: Option<Duration>,
}

impl Prompter {
    /// Asks `host`, for as long as it takes.
    pub fn new(host: Arc<dyn PromptHost>) -> Self {
        Self {
            host: Some(host),
            timeout: None,
        }
    }

    /// No host: every prompt is denied.
    pub fn none() -> Self {
        Self::default()
    }

    /// Denies a prompt the host hasn't answered within `limit`.
    pub fn with_timeout(mut self, limit: Duration) -> Self {
        self.timeout = Some(limit);
        self
    }

    /// The host's answer to `request`, or deny: when there is no host, when
    /// it fails, panics or drops the request, and when it doesn't answer in
    /// time.
    pub async fn ask(&self, request: PromptRequest) -> PromptAnswer {
        let Some(host) = self.host.clone() else {
            tracing::warn!(
                target: "fleetify::agents::prompt",
                tool = %request.tool_name,
                "no approval host: the request is denied"
            );
            return PromptAnswer::deny(NO_ANSWER);
        };
        let tool = request.tool_name.clone();
        // On its own task, so a host that panics denies this request
        // instead of taking the driver down with it. The guard ends that
        // task with this ask, on a timeout or when the ask is dropped.
        let mut asked = AbortOnDrop(tokio::spawn(async move { host.ask(request).await }));
        let joined = match self.timeout {
            None => (&mut asked.0).await,
            Some(limit) => match tokio::time::timeout(limit, &mut asked.0).await {
                Ok(joined) => joined,
                Err(_) => {
                    tracing::warn!(
                        target: "fleetify::agents::prompt",
                        %tool,
                        limit_secs = limit.as_secs(),
                        "no answer in time: the request is denied"
                    );
                    return PromptAnswer::deny(NO_ANSWER);
                }
            },
        };
        match joined {
            Ok(Ok(answer)) => answer,
            Ok(Err(e)) => {
                tracing::warn!(
                    target: "fleetify::agents::prompt",
                    %tool,
                    error = %e,
                    "the approval host failed: the request is denied"
                );
                PromptAnswer::deny(NO_ANSWER)
            }
            Err(e) => {
                tracing::warn!(
                    target: "fleetify::agents::prompt",
                    %tool,
                    error = %e,
                    "the approval host dropped the request: it is denied"
                );
                PromptAnswer::deny(NO_ANSWER)
            }
        }
    }

    /// Hands `change` to the host and says whether the host heard it. With
    /// no host it is only logged: nothing applies it either way. A host
    /// whose `mode_change` panics has not heard it; the panic stops here,
    /// and the driver denies the request that carried the change.
    pub fn report(&self, change: ModeChange) -> bool {
        let Some(host) = &self.host else {
            tracing::warn!(
                target: "fleetify::agents::prompt",
                via = %change.via,
                requested = ?change.requested,
                "the agent asked to change its permissions; nothing applied it"
            );
            return true;
        };
        let via = change.via.clone();
        let heard =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host.mode_change(change)))
                .is_ok();
        if !heard {
            tracing::warn!(
                target: "fleetify::agents::prompt",
                %via,
                "the approval host failed to hear a permission change"
            );
        }
        heard
    }
}
