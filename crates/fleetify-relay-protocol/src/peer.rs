//! One end of the schema conversation over an open channel: capabilities
//! first, then calls, replies and events, with the must-understand rule
//! applied in one place.
//!
//! [`Peer`] turns messages into bytes and bytes into [`Incoming`] values. It
//! does no I/O; the layers below carry the bytes.

use std::collections::BTreeSet;

use crate::codec::DecodeError;
use crate::schema::{
    peek, Call, CallBody, Capabilities, CapabilityFlags, Close, CommandOp, ErrorCode, ErrorReply,
    Message, Reply, ReplyBody, SessionEvent,
};

/// What arrived from the other end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// The other end's capabilities: calls can be made from now on.
    Ready,
    /// A call to carry out and answer with [`Peer::reply`].
    Call(Call),
    /// The answer to one of this end's calls.
    Reply(Reply),
    Event(SessionEvent),
    /// The other end is closing the channel.
    Close(Close),
    /// A message of a kind this version doesn't know, sent as safe to
    /// ignore.
    Ignored,
    /// A call that holds something this version must understand and doesn't.
    /// Nothing of it is carried out: send `answer`, which denies it.
    Denied {
        call_id: u64,
        error: DecodeError,
        answer: Vec<u8>,
    },
    /// A reply this version can't read: the call it answers failed.
    UnreadableReply {
        call_id: u64,
        error: DecodeError,
    },
    /// An event this version can't read and may not skip. Stop applying the
    /// session's events and show that a newer version is needed; never skip
    /// it silently.
    UnreadableEvent {
        session_id: Option<String>,
        error: DecodeError,
    },
}

/// A failure that ends the conversation. Send [`PeerError::close_message`],
/// then close the channel.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PeerError {
    #[error("undecodable message: {0}")]
    Decode(DecodeError),
    #[error("the other end sent a message before its capabilities")]
    NotReady,
    #[error("the other end sent its capabilities twice")]
    DuplicateCapabilities,
    #[error("the other end requires capabilities {0:?} this end lacks")]
    MissingCapabilities(CapabilityFlags),
    #[error("a reply to call {0}, which isn't waiting for one")]
    UnexpectedReply(u64),
    #[error("the other end's capabilities haven't arrived yet")]
    PeerNotReady,
    #[error("the other end lacks capability {0:?}, which the call needs")]
    PeerLacks(CapabilityFlags),
}

impl PeerError {
    /// The [`Close`] message that tells the other end why.
    pub fn close_message(&self) -> Vec<u8> {
        let code = match self {
            Self::Decode(error) if error.must_deny() => ErrorCode::Denied,
            Self::Decode(_) | Self::NotReady | Self::DuplicateCapabilities => ErrorCode::Malformed,
            Self::MissingCapabilities(_) | Self::PeerLacks(_) => ErrorCode::Unsupported,
            Self::UnexpectedReply(_) | Self::PeerNotReady => ErrorCode::Denied,
        };
        Message::Close(Close {
            code,
            message: Some(self.to_string()),
        })
        .encode()
    }
}

/// One end of the conversation.
#[derive(Debug, Clone)]
pub struct Peer {
    local: Capabilities,
    remote: Option<Capabilities>,
    next_call_id: u64,
    pending: BTreeSet<u64>,
}

impl Peer {
    /// An end with `local` capabilities. Its first message is
    /// [`Peer::capabilities_message`].
    pub fn new(local: Capabilities) -> Self {
        Self {
            local,
            remote: None,
            next_call_id: 1,
            pending: BTreeSet::new(),
        }
    }

    /// The message that must go first: this end's capabilities.
    pub fn capabilities_message(&self) -> Vec<u8> {
        Message::Capabilities(self.local.clone()).encode()
    }

    /// The other end's capabilities, once they arrived.
    pub fn remote_capabilities(&self) -> Option<&Capabilities> {
        self.remote.as_ref()
    }

    /// Whether the capabilities of both ends allow `flags`.
    pub fn both_support(&self, flags: CapabilityFlags) -> bool {
        self.local.supported.contains(flags)
            && self
                .remote
                .as_ref()
                .is_some_and(|remote| remote.supported.contains(flags))
    }

    /// Makes a call: returns its ID, which the reply names, and the message
    /// to send.
    pub fn call(&mut self, body: CallBody) -> Result<(u64, Vec<u8>), PeerError> {
        let remote = self.remote.as_ref().ok_or(PeerError::PeerNotReady)?;
        let needs = match &body {
            CallBody::Command(command) if matches!(command.op, CommandOp::Answer(_)) => {
                CapabilityFlags::PROMPTS
            }
            CallBody::OpenSession(open) if open.resume_from.is_some() => CapabilityFlags::RESUME,
            _ => CapabilityFlags::NONE,
        };
        if !remote.supported.contains(needs) {
            return Err(PeerError::PeerLacks(needs.without(remote.supported)));
        }
        let call_id = self.next_call_id;
        self.next_call_id += 1;
        self.pending.insert(call_id);
        Ok((call_id, Message::Call(Call { call_id, body }).encode()))
    }

    /// The answer to call `call_id`.
    pub fn reply(&self, call_id: u64, body: ReplyBody) -> Vec<u8> {
        Message::Reply(Reply { call_id, body }).encode()
    }

    /// An event of a session the other end opened.
    pub fn event(&self, event: SessionEvent) -> Vec<u8> {
        Message::Event(event).encode()
    }

    /// The last message before closing the channel.
    pub fn close(&self, code: ErrorCode, message: Option<String>) -> Vec<u8> {
        Message::Close(Close { code, message }).encode()
    }

    /// Reads one message from the other end.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Incoming, PeerError> {
        let message = match Message::decode(bytes) {
            Ok(message) => message,
            Err(error) => return self.undecodable(bytes, error),
        };
        if let Message::Capabilities(capabilities) = message {
            if self.remote.is_some() {
                return Err(PeerError::DuplicateCapabilities);
            }
            // A required bit this end doesn't know is one it lacks.
            let missing = capabilities.required.without(self.local.supported);
            if !missing.is_empty() {
                return Err(PeerError::MissingCapabilities(missing));
            }
            self.remote = Some(capabilities);
            return Ok(Incoming::Ready);
        }
        if self.remote.is_none() && !matches!(message, Message::Close(_)) {
            return Err(PeerError::NotReady);
        }
        Ok(match message {
            Message::Capabilities(_) => unreachable!("handled above"),
            Message::Call(call) => Incoming::Call(call),
            Message::Reply(reply) => {
                if !self.pending.remove(&reply.call_id) {
                    return Err(PeerError::UnexpectedReply(reply.call_id));
                }
                Incoming::Reply(reply)
            }
            Message::Event(event) => Incoming::Event(event),
            Message::Close(close) => Incoming::Close(close),
            Message::Unknown(_) => Incoming::Ignored,
        })
    }

    /// A message that failed to decode. One that only holds something this
    /// version must understand and doesn't is denied precisely when it is a
    /// call, a reply or an event; anything else ends the conversation.
    fn undecodable(&mut self, bytes: &[u8], error: DecodeError) -> Result<Incoming, PeerError> {
        if !error.must_deny() {
            return Err(PeerError::Decode(error));
        }
        let peeked = peek(bytes);
        if self.remote.is_none() {
            return Err(PeerError::Decode(error));
        }
        match (peeked.variant, peeked.call_id) {
            (Some(2), Some(call_id)) => {
                let answer = self.reply(
                    call_id,
                    ReplyBody::Error(ErrorReply {
                        code: ErrorCode::Denied,
                        message: Some(error.to_string()),
                    }),
                );
                Ok(Incoming::Denied {
                    call_id,
                    error,
                    answer,
                })
            }
            (Some(3), Some(call_id)) if self.pending.remove(&call_id) => {
                Ok(Incoming::UnreadableReply { call_id, error })
            }
            (Some(4), _) => Ok(Incoming::UnreadableEvent {
                session_id: peeked.session_id,
                error,
            }),
            _ => Err(PeerError::Decode(error)),
        }
    }
}
